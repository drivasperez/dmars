//! Shared helpers for the corpus/assembler benches. Kept under
//! `benches/shared/` so Cargo's bench discovery doesn't try to treat it as
//! a benchmark binary of its own.
//!
//! `#[path]`-included into each bench as a fresh module, so individual
//! bench crates may only pull a subset of helpers. Suppress the resulting
//! dead-code warnings here rather than at every call site.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn pmars_bin() -> PathBuf {
    repo_root().join("target/oracle/pmars")
}

/// The six curated warriors kept in `warriors/`. These are the ones our
/// oracle_compare test suite asserts byte-compat for, so every assembler
/// bench can safely assume they parse.
pub const CURATED: &[&str] = &[
    "validate",
    "test_eval",
    "rave",
    "pspace",
    "flashpaper",
    "aeka",
];

pub fn curated_paths() -> Vec<PathBuf> {
    let wdir = repo_root().join("warriors");
    CURATED
        .iter()
        .map(|n| wdir.join(format!("{n}.red")))
        .collect()
}

pub fn curated_sources() -> Vec<(String, String)> {
    curated_paths()
        .into_iter()
        .map(|p| {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let body = std::fs::read_to_string(&p).expect("read curated warrior");
            (name, body)
        })
        .collect()
}

/// Every `.red` file under `warriors/corpus/`. Order is stable
/// (alphabetical) so bench-to-bench comparisons aren't perturbed by
/// filesystem quirks.
pub fn corpus_paths() -> Vec<PathBuf> {
    let root = repo_root().join("warriors/corpus");
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|s| s.to_str()) == Some("red") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub fn corpus_sources() -> Vec<String> {
    corpus_paths()
        .into_iter()
        .map(|p| std::fs::read_to_string(p).expect("read corpus warrior"))
        .collect()
}

/// Ensure pmars is built. Callers should invoke this once at top of bench
/// setup — the binary cost is small if the stamp file says it's current.
pub fn ensure_pmars_built() {
    let bin = pmars_bin();
    if bin.exists() {
        return;
    }
    let script = repo_root().join("scripts/build-pmars.sh");
    let status = std::process::Command::new(&script)
        .status()
        .expect("run build-pmars.sh");
    assert!(status.success(), "build-pmars.sh failed");
}

/// Run pmars on a batch of warriors, silencing output. Caller is
/// responsible for keeping batches under pmars's MAXWARRIOR limit (~36).
pub fn run_pmars_batch(paths: &[&Path]) {
    use std::process::{Command, Stdio};
    let status = Command::new(pmars_bin())
        .args(["-A", "-r", "2"])
        .args(paths)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("invoke pmars");
    // Some corpus warriors pmars rejects (malformed input). A non-zero exit
    // here is expected for those; we're timing the wall-clock work, not
    // asserting correctness.
    let _ = status;
}

/// Batch size that fits inside pmars's MAXWARRIOR limit with headroom.
/// pmars errors at ~36; 20 leaves slack for any command-line length caps
/// on unusual filesystems.
pub const PMARS_BATCH_SIZE: usize = 20;
