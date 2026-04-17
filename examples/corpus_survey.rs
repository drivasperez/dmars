//! Corpus progress meter. Walks `warriors/corpus/` and reports, for every
//! warrior: whether DMARS assembles it at all, and whether the assembled
//! output matches pmars byte-for-byte. Useful as a ratchet while building
//! out expander features — the "match" count should monotonically climb.
//!
//! Run with `cargo run --release --example corpus_survey`. Expects
//! `scripts/build-pmars.sh` to have been run first (the oracle test harness
//! will do it for you on first `cargo t`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use dmars::asm::listing::ListingOutput;

fn main() {
    let root = repo_root().join("warriors/corpus");
    if !root.exists() {
        eprintln!("no corpus at {root:?}; run `python3 fetch_corpus.py` first");
        std::process::exit(1);
    }

    let mut warriors = collect_warriors(&root);
    warriors.sort();

    let mut assembles = 0;
    let mut matches_pmars = 0;
    let mut failures: Vec<(PathBuf, String)> = Vec::new();

    for path in &warriors {
        let source = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                failures.push((path.clone(), format!("read error: {e}")));
                continue;
            }
        };

        let dmars_result = dmars::asm::assemble(&source);
        let pmars_raw = run_pmars(path);
        let pmars = parse_pmars_listing(&pmars_raw);
        let pmars_fails = pmars.instructions.is_empty();

        match (dmars_result, pmars_fails) {
            (Ok(dmars), false) => {
                assembles += 1;
                if listings_equivalent(&dmars, &pmars) {
                    matches_pmars += 1;
                } else {
                    failures.push((
                        path.clone(),
                        "assembles but disagrees with pmars".to_string(),
                    ));
                }
            }
            (Ok(_), true) => {
                // DMARS accepts a warrior pmars rejects. That's a compatibility
                // bug — we should probably reject too.
                assembles += 1;
                failures.push((
                    path.clone(),
                    "DMARS accepted; pmars rejected".to_string(),
                ));
            }
            (Err(_), true) => {
                // Both reject. Pmars-compatible rejection. Count as a match.
                matches_pmars += 1;
            }
            (Err(e), false) => {
                // pmars accepts, we don't — genuine feature gap.
                failures.push((path.clone(), format!("dmars: {e}")));
            }
        }
    }

    let total = warriors.len();
    println!("Corpus: {total} warriors under {}", root.display());
    println!("  DMARS assembles            : {assembles}/{total}");
    println!("  Agrees with pmars          : {matches_pmars}/{total}   (successful match or both-reject)");
    // Surface every asymmetry, broken into the three buckets that
    // matter (same-output disagreements, dmars-only-accepts,
    // dmars-only-rejects). Anything not listed is a clean match.
    let cat = |needle: &str| -> Vec<&str> {
        failures
            .iter()
            .filter(|(_, err)| err.contains(needle))
            .map(|(p, _)| p.file_name().unwrap_or_default().to_str().unwrap_or(""))
            .collect()
    };
    let disagrees = cat("disagrees");
    let dmars_only = cat("DMARS accepted");
    let pmars_only: Vec<&str> = failures
        .iter()
        .filter(|(_, err)| err.starts_with("dmars"))
        .map(|(p, _)| p.file_name().unwrap_or_default().to_str().unwrap_or(""))
        .collect();
    let print_bucket = |label: &str, items: &[&str]| {
        if items.is_empty() {
            return;
        }
        println!("  {label} ({}):", items.len());
        for name in items {
            println!("    {name}");
        }
    };
    print_bucket("Both accept, output disagrees", &disagrees);
    print_bucket("DMARS accepts, pmars rejects", &dmars_only);
    print_bucket("pmars accepts, DMARS rejects", &pmars_only);
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn collect_warriors(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|s| s.to_str()) == Some("red") {
                out.push(path);
            }
        }
    }
    out
}

fn run_pmars(warrior: &Path) -> String {
    let bin = repo_root().join("target/oracle/pmars");
    let output = Command::new(&bin)
        .arg("-A")
        .arg("-r")
        .arg("2")
        .arg(warrior)
        .output()
        .expect("pmars invocation failed — did you run scripts/build-pmars.sh?");
    let mut out = String::from_utf8_lossy(&output.stdout).into_owned();
    out.push_str(&String::from_utf8_lossy(&output.stderr));
    out
}

/// Compare DMARS and pmars listings on the fields that matter: instruction
/// count, ORG, and every (opcode, modifier, mode, value) tuple. Labels and
/// header metadata are intentionally ignored.
fn listings_equivalent(d: &ListingOutput, p: &ListingOutput) -> bool {
    if d.org != p.org || d.instructions.len() != p.instructions.len() {
        return false;
    }
    d.instructions.iter().zip(&p.instructions).all(|(a, b)| {
        a.opcode == b.opcode
            && a.modifier == b.modifier
            && a.a_mode == b.a_mode
            && a.a_value == b.a_value
            && a.b_mode == b.b_mode
            && a.b_value == b.b_value
    })
}

// ----- minimal pmars -A listing parser (duplicate of tests/common for now) -----

fn parse_pmars_listing(output: &str) -> ListingOutput {
    let mut parsed = ListingOutput::default();
    for raw_line in output.lines() {
        let trimmed = raw_line.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(target) = parse_org_line(trimmed) {
            parsed.org = Some(target);
            continue;
        }
        if let Some(inst) = parse_instruction_line(trimmed) {
            parsed.instructions.push(inst);
        }
    }
    parsed
}

fn parse_org_line(line: &str) -> Option<dmars::asm::listing::OrgTarget> {
    let rest = line.trim_start().strip_prefix("ORG")?.trim();
    if rest.is_empty() {
        return None;
    }
    if let Ok(n) = rest.parse::<i64>() {
        Some(dmars::asm::listing::OrgTarget::Numeric(n))
    } else {
        Some(dmars::asm::listing::OrgTarget::Symbolic(rest.to_string()))
    }
}

fn parse_instruction_line(line: &str) -> Option<dmars::asm::listing::Instruction> {
    if line.len() < 7 {
        return None;
    }
    let label_field = &line[..6];
    let after_label = &line[6..];
    let label = {
        let t = label_field.trim();
        if t.is_empty() {
            None
        } else if t.chars().next()?.is_ascii_alphabetic() {
            Some(t.to_string())
        } else {
            return None;
        }
    };
    let rest = after_label.trim_start();
    let (opcode, after_opcode) = rest.split_once('.')?;
    let opcode = opcode.trim().to_string();
    if opcode.is_empty() || !opcode.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut mod_end = 0;
    for (i, c) in after_opcode.char_indices() {
        if c.is_ascii_alphabetic() {
            mod_end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if mod_end == 0 {
        return None;
    }
    let modifier = after_opcode[..mod_end].to_string();
    let after_mod = after_opcode[mod_end..].trim_start();
    let (a_mode, a_rest) = split_mode_symbol(after_mod)?;
    let (a_value_str, after_a) = a_rest
        .trim_start()
        .split_once(',')
        .map(|(v, r)| (v.trim(), r.trim_start()))?;
    let a_value: i64 = a_value_str.parse().ok()?;
    let (b_mode, b_rest) = split_mode_symbol(after_a)?;
    let b_value: i64 = b_rest.split_whitespace().next()?.parse().ok()?;
    Some(dmars::asm::listing::Instruction {
        label,
        opcode,
        modifier,
        a_mode,
        a_value,
        b_mode,
        b_value,
        source_line: None,
    })
}

fn split_mode_symbol(s: &str) -> Option<(char, &str)> {
    let s = s.trim_start();
    let ch = s.chars().next()?;
    if matches!(ch, '#' | '$' | '@' | '<' | '>' | '*' | '{' | '}') {
        Some((ch, &s[ch.len_utf8()..]))
    } else {
        None
    }
}
