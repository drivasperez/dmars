#!/usr/bin/env python3
"""Fetch a corpus of real Redcode warriors for DMARS snapshot testing.

Source:
    https://github.com/n1LS/redcode-warriors  (~568 flat-layout .red files
    collected from historical KOTH hills; suitable as a broad regression
    corpus for preprocessor and assembler output.)

Behaviour:
    * Enumerates warriors via the GitHub git-trees API in a single request.
    * Downloads each `.red` file over HTTPS (urllib, stdlib only).
    * Filters out files that don't look like Redcode (missing `;redcode`
      header, empty, or absurdly large).
    * Normalises line endings to LF and writes into
      `warriors/corpus/<source>/<name>.red`.
    * Idempotent — already-present files are skipped unless `--force`.
    * Optional `--emit-test` writes `tests/corpus_oracle.rs`, a snapshot
      test that drives the existing pmars oracle across every corpus file.
      This file is intentionally separate from `tests/oracle_listing.rs`
      so the curated and corpus tests don't collide.

Typical usage:
    python3 fetch_corpus.py                 # fetch everything
    python3 fetch_corpus.py --limit 50      # quick sample for iteration
    python3 fetch_corpus.py --standard 94   # skip warriors declaring ICWS-88
    python3 fetch_corpus.py --emit-test     # also write the oracle test

Environment knobs:
    GITHUB_TOKEN    — set if anonymous API rate limit (60/hr) bites.

Run without arguments for the common case.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable

REPO_ROOT = Path(__file__).resolve().parent
CORPUS_ROOT = REPO_ROOT / "warriors" / "corpus"

# Sources are (nickname, owner, repo, branch, subdir). The subdir is the
# path within the repo under which `.red` files live; "" means repo root.
SOURCES: list[tuple[str, str, str, str, str]] = [
    ("n1LS", "n1LS", "redcode-warriors", "master", ""),
]

USER_AGENT = "dmars-fetch-corpus/1.0 (+https://github.com/anthropics/claude-code)"
MAX_WARRIOR_BYTES = 64 * 1024  # Anything bigger almost certainly isn't a warrior.
REDCODE_HEADER_RE = re.compile(r"^\s*;\s*redcode", re.IGNORECASE | re.MULTILINE)
# Matches header variants: ";redcode", ";redcode-94", ";redcode-88", ";redcode-94nop", etc.
STANDARD_RE = re.compile(r"^\s*;\s*redcode(?:-([a-z0-9]+))?", re.IGNORECASE | re.MULTILINE)


@dataclass
class FetchStats:
    attempted: int = 0
    written: int = 0
    skipped_existing: int = 0
    skipped_filtered: int = 0
    skipped_standard: int = 0
    errors: int = 0


def github_headers() -> dict[str, str]:
    headers = {"User-Agent": USER_AGENT, "Accept": "application/vnd.github+json"}
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"
    return headers


def http_get(url: str, *, accept: str | None = None, retries: int = 3) -> bytes:
    """GET a URL with simple exponential backoff on transient failures."""
    headers = {"User-Agent": USER_AGENT}
    if accept:
        headers["Accept"] = accept
    last_err: Exception | None = None
    for attempt in range(retries):
        req = urllib.request.Request(url, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.read()
        except urllib.error.HTTPError as e:
            # 403/429 → rate limited. Back off and retry.
            if e.code in (403, 429) and attempt + 1 < retries:
                wait = 2 ** attempt
                print(f"  rate-limited on {url} (HTTP {e.code}); sleeping {wait}s",
                      file=sys.stderr)
                time.sleep(wait)
                last_err = e
                continue
            # 404 is fatal for a single file; bubble up.
            raise
        except urllib.error.URLError as e:
            last_err = e
            if attempt + 1 < retries:
                time.sleep(2 ** attempt)
                continue
            raise
    if last_err:
        raise last_err
    raise RuntimeError(f"giving up on {url}")


def list_red_files(owner: str, repo: str, branch: str, subdir: str) -> list[str]:
    """Return repo-relative paths of every .red file in the given repo/branch.

    Uses the git-trees API with recursive=1 so we get the whole tree in one
    request. Falls back to an empty list (logged) if the API refuses.
    """
    api = f"https://api.github.com/repos/{owner}/{repo}/git/trees/{branch}?recursive=1"
    req = urllib.request.Request(api, headers=github_headers())
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            payload = json.loads(resp.read())
    except urllib.error.HTTPError as e:
        if e.code in (401, 403):
            print(
                f"  GitHub API returned {e.code} enumerating {owner}/{repo}. "
                f"Set GITHUB_TOKEN to raise the rate limit.",
                file=sys.stderr,
            )
        raise

    if payload.get("truncated"):
        # Happens on enormous repos; n1LS/redcode-warriors is 568 files so
        # we expect the single request to suffice. Warn loudly if not.
        print(
            f"  WARNING: tree listing for {owner}/{repo} was truncated; some "
            f"warriors may be missing. Consider paginating via Contents API.",
            file=sys.stderr,
        )

    prefix = subdir.strip("/")
    results: list[str] = []
    for entry in payload.get("tree", []):
        if entry.get("type") != "blob":
            continue
        path = entry.get("path", "")
        if not path.endswith(".red"):
            continue
        if prefix and not path.startswith(prefix + "/"):
            continue
        results.append(path)
    results.sort()
    return results


def looks_like_redcode(text: str) -> bool:
    """Cheap sanity check: a real warrior starts with a ;redcode header."""
    if not text.strip():
        return False
    # Only scan the first ~2KB; headers live at the top.
    head = text[:2048]
    return bool(REDCODE_HEADER_RE.search(head))


def detected_standard(text: str) -> str | None:
    """Return the ICWS standard declared in the header, or None if generic."""
    m = STANDARD_RE.search(text[:2048])
    if not m:
        return None
    return (m.group(1) or "").lower() or None


def sanitize_name(path: str) -> str:
    """Flatten a repo-relative path into a filesystem-safe basename.

    e.g. `warriors/Koenigstuhl/94/pattelsvirus.red` → `Koenigstuhl_94_pattelsvirus.red`.
    """
    clean = path.replace("\\", "/").strip("/")
    # Drop a leading subdir prefix common to some repos (e.g. "warriors/").
    return clean.replace("/", "_")


def normalize_newlines(raw: bytes) -> str:
    # Redcode is ASCII; decode permissively and force LF.
    text = raw.decode("utf-8", errors="replace")
    return text.replace("\r\n", "\n").replace("\r", "\n")


def fetch_source(
    source: tuple[str, str, str, str, str],
    *,
    limit: int | None,
    force: bool,
    standard_filter: str | None,
    stats: FetchStats,
) -> None:
    nickname, owner, repo, branch, subdir = source
    dest_dir = CORPUS_ROOT / nickname
    dest_dir.mkdir(parents=True, exist_ok=True)
    print(f"[{nickname}] enumerating {owner}/{repo}@{branch}…", flush=True)
    try:
        paths = list_red_files(owner, repo, branch, subdir)
    except Exception as e:  # pylint: disable=broad-except
        print(f"  failed to enumerate: {e}", file=sys.stderr)
        stats.errors += 1
        return
    print(f"[{nickname}] found {len(paths)} .red files")

    if limit is not None:
        paths = paths[:limit]

    for path in paths:
        stats.attempted += 1
        out_name = sanitize_name(path)
        out_path = dest_dir / out_name
        if out_path.exists() and not force:
            stats.skipped_existing += 1
            continue

        raw_url = f"https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{path}"
        try:
            raw = http_get(raw_url)
        except Exception as e:  # pylint: disable=broad-except
            print(f"  ERR  {path}: {e}", file=sys.stderr)
            stats.errors += 1
            continue

        if len(raw) > MAX_WARRIOR_BYTES:
            stats.skipped_filtered += 1
            continue

        text = normalize_newlines(raw)
        if not looks_like_redcode(text):
            stats.skipped_filtered += 1
            continue

        standard = detected_standard(text)
        if standard_filter:
            # e.g. --standard 94 accepts "94", "94nop", "94b", unprefixed.
            declared = standard or ""
            if not (declared == "" or declared.startswith(standard_filter)):
                stats.skipped_standard += 1
                continue

        # Trailing newline for POSIX politeness.
        if not text.endswith("\n"):
            text += "\n"
        out_path.write_text(text, encoding="utf-8")
        stats.written += 1

    print(
        f"[{nickname}] done: wrote {stats.written}, "
        f"skipped {stats.skipped_existing} existing / "
        f"{stats.skipped_filtered} filtered / "
        f"{stats.skipped_standard} wrong-standard, "
        f"errors {stats.errors}"
    )


ORACLE_TEST_RS = r"""//! Auto-generated by `fetch_corpus.py --emit-test`. Safe to delete.
//!
//! Snapshots the pmars listing for every warrior under `warriors/corpus/`
//! so regressions in the oracle pipeline surface as diffable insta output.
//! Kept separate from `oracle_listing.rs` so the curated-warrior suite and
//! the large corpus suite evolve independently.
//!
//! Run with:
//!     cargo t --test corpus_oracle -- --nocapture
//!
//! On first run, review the generated snapshots under
//! `tests/snapshots/corpus_oracle/` with `cargo insta review`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{parse_listing, run_pmars_listing};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("warriors/corpus")
}

fn collect_warriors(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|s| s.to_str()) == Some("red") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Stable slug from a corpus path. `warriors/corpus/n1LS/dwarf.red` →
/// `n1LS__dwarf`. Used as the per-warrior snapshot suffix.
fn slug_for(root: &Path, warrior: &Path) -> String {
    let rel = warrior.strip_prefix(root).unwrap_or(warrior);
    rel.with_extension("")
        .to_string_lossy()
        .replace(['/', '\\'], "__")
}

#[test]
fn corpus_oracle() {
    let root = corpus_dir();
    if !root.exists() {
        eprintln!("warriors/corpus missing; run `python3 fetch_corpus.py` first");
        return;
    }
    let warriors = collect_warriors(&root);
    assert!(!warriors.is_empty(), "corpus is empty; did fetch_corpus.py run?");

    for warrior in warriors {
        let slug = slug_for(&root, &warrior);
        let raw = run_pmars_listing(&warrior);
        let parsed = parse_listing(&raw);
        insta::with_settings!({
            description => &format!("pmars -A -r 2 {}", warrior.display()),
            snapshot_suffix => &slug,
        }, {
            insta::assert_debug_snapshot!("parsed", parsed);
        });
    }
}
"""


def emit_test_file() -> None:
    target = REPO_ROOT / "tests" / "corpus_oracle.rs"
    if target.exists():
        print(f"  {target.relative_to(REPO_ROOT)} exists; leaving it alone.")
        return
    target.write_text(ORACLE_TEST_RS, encoding="utf-8")
    print(f"  wrote {target.relative_to(REPO_ROOT)}")


def parse_args(argv: Iterable[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--limit", type=int, default=None,
                   help="cap warriors per source (for quick iteration)")
    p.add_argument("--force", action="store_true",
                   help="re-download files that already exist locally")
    p.add_argument("--standard", default=None,
                   help="only keep warriors whose header matches this standard "
                        "(e.g. '94', '94nop', '88'); unversioned headers always pass")
    p.add_argument("--emit-test", action="store_true",
                   help="also write tests/corpus_oracle.rs (won't overwrite)")
    p.add_argument("--sources", nargs="+", default=None,
                   help="subset of source nicknames to fetch; defaults to all")
    return p.parse_args(list(argv))


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    sources = SOURCES
    if args.sources:
        wanted = set(args.sources)
        sources = [s for s in SOURCES if s[0] in wanted]
        missing = wanted - {s[0] for s in sources}
        if missing:
            print(f"unknown sources: {sorted(missing)}", file=sys.stderr)
            return 2

    CORPUS_ROOT.mkdir(parents=True, exist_ok=True)

    stats = FetchStats()
    for src in sources:
        fetch_source(
            src,
            limit=args.limit,
            force=args.force,
            standard_filter=args.standard,
            stats=stats,
        )

    print()
    print("=== summary ===")
    print(f"attempted        : {stats.attempted}")
    print(f"written          : {stats.written}")
    print(f"skipped existing : {stats.skipped_existing}")
    print(f"skipped filtered : {stats.skipped_filtered}")
    print(f"skipped std-mismatch: {stats.skipped_standard}")
    print(f"errors           : {stats.errors}")

    if args.emit_test:
        print()
        print("=== emitting test file ===")
        emit_test_file()

    # Non-zero if nothing useful happened, or if we hit errors with no
    # successful downloads to offset them (a pure-failure run should fail CI).
    if stats.errors and stats.written == 0:
        return 1
    if stats.written == 0 and stats.skipped_existing == 0:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
