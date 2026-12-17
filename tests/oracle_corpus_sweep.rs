//! Per-corpus pmars-parity sweep across `warriors/corpus/koenigstuhl/`.
//!
//! For every `*.red` under each archive subdirectory, run both
//! `dmars::asm::assemble` and `dmars::oracle::assemble` and classify
//! the result into one of:
//!
//!   * **match**          — both accept, every (opcode, modifier, mode,
//!                          value) field agrees. The good case.
//!   * **disagree**       — both accept, listings differ. A real
//!                          correctness gap; failing this is the
//!                          strictest signal.
//!   * **dmars-only**     — dmars accepts, pmars rejects. dmars is too
//!                          permissive on this input.
//!   * **pmars-only**     — pmars accepts, dmars rejects. dmars has a
//!                          missing feature or a regression.
//!   * **both-reject**    — symmetric rejection. Counted as compatible.
//!
//! Each archive (`94/`, `tiny/`, …) is its own `#[test]` so failures
//! pinpoint the corpus and tests parallelise where possible. The
//! oracle FFI serialises through a global mutex internally, so total
//! wall-time is dominated by the largest corpus.
//!
//! Baselines are pinned per corpus. Each test asserts:
//!
//!   * the match count never falls below the pinned floor (parity
//!     ratchet — feature work tightens it; regressions trip it),
//!   * the disagree count never rises above the pinned ceiling
//!     (real correctness regressions surface here).
//!
//! Bumping a floor or *lowering* a ceiling is a deliberate ratchet
//! move and should accompany the change that drives the win — never
//! an independent edit to silence a regression. Raising a ceiling
//! should be paired with a tracked bug entry explaining the new
//! divergence, not silently absorbed.
//!
//! Gated behind `oracle-pmars` because we use the in-process FFI.

#![cfg(feature = "oracle-pmars")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use dmars::asm::listing::{Instruction, ListingOutput};

#[derive(Debug, Default, Clone)]
struct Counts {
    total: usize,
    matched: usize,
    disagree: usize,
    dmars_only: usize,
    pmars_only: usize,
    both_reject: usize,
    /// First few both-accept disagreements with a one-line summary,
    /// captured for actionable failure messages. Kept small so the
    /// panic stays readable.
    disagreements: Vec<String>,
}

impl Counts {
    fn classify(&mut self, dmars: Result<ListingOutput, ()>, pmars: Result<ListingOutput, ()>) {
        self.total += 1;
        match (dmars, pmars) {
            (Ok(d), Ok(p)) => {
                if listings_equivalent(&d, &p) {
                    self.matched += 1;
                } else {
                    self.disagree += 1;
                }
            }
            (Ok(_), Err(_)) => self.dmars_only += 1,
            (Err(_), Ok(_)) => self.pmars_only += 1,
            (Err(_), Err(_)) => self.both_reject += 1,
        }
    }
}

fn listings_equivalent(d: &ListingOutput, p: &ListingOutput) -> bool {
    if d.org != p.org || d.instructions.len() != p.instructions.len() {
        return false;
    }
    d.instructions.iter().zip(&p.instructions).all(eq_instr)
}

fn eq_instr(pair: (&Instruction, &Instruction)) -> bool {
    let (a, b) = pair;
    a.opcode == b.opcode
        && a.modifier == b.modifier
        && a.a_mode == b.a_mode
        && a.a_value == b.a_value
        && a.b_mode == b.b_mode
        && a.b_value == b.b_value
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
    out.sort();
    out
}

fn sweep(corpus: &str) -> Counts {
    let root = common::repo_root()
        .join("warriors/corpus/koenigstuhl")
        .join(corpus);
    assert!(
        root.is_dir(),
        "{corpus}: missing corpus directory {}",
        root.display()
    );

    let warriors = collect_warriors(&root);
    let mut counts = Counts::default();
    let mut disagreements: Vec<(PathBuf, String)> = Vec::new();

    for path in &warriors {
        let source = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(_) => continue, // unreadable file, skip silently
        };

        let dmars = dmars::asm::assemble(&source).map_err(|_| ());
        // The oracle returns Err on pmars-level reject (errorcode != 0)
        // *or* on shim I/O failure. Treat both as "pmars rejected" for
        // sweep purposes — distinguishing them isn't useful at this
        // resolution.
        let pmars = dmars::oracle::assemble(&source)
            .map_err(|_| ())
            .and_then(|p| {
                // pmars's "silent failure" mode: errorcode == 0 but the
                // listing is empty and there are errors in the parsed
                // diagnostics. Don't count that as an accept; we want the
                // sweep to be honest about cases where pmars walked away
                // from the input even without a non-zero errorcode.
                if p.instructions.is_empty() && !p.errors.is_empty() {
                    Err(())
                } else {
                    Ok(p)
                }
            });

        let pre_disagree = counts.disagree;
        counts.classify(dmars.clone(), pmars.clone());
        if counts.disagree > pre_disagree && disagreements.len() < 5 {
            // Capture a few first-disagreements for the panic message
            // so test output is actionable instead of just "N != M".
            let summary = match (&dmars, &pmars) {
                (Ok(d), Ok(p)) => format!(
                    "dmars={} pmars={} (org dmars={:?} pmars={:?})",
                    d.instructions.len(),
                    p.instructions.len(),
                    d.org,
                    p.org
                ),
                _ => "(both should have been Ok)".into(),
            };
            disagreements.push((path.clone(), summary));
        }
    }

    eprintln!(
        "[{corpus}] total={} match={} disagree={} dmars_only={} pmars_only={} both_reject={}",
        counts.total,
        counts.matched,
        counts.disagree,
        counts.dmars_only,
        counts.pmars_only,
        counts.both_reject,
    );

    counts.disagreements = disagreements
        .into_iter()
        .map(|(p, s)| format!("  {}: {s}", p.strip_prefix(&root).unwrap_or(&p).display()))
        .collect();
    counts
}

/// Per-corpus baseline. Numbers below are *post-`;assert`-enforcement
/// and post-MAXLENGTH-enforcement* — the assembler now rejects
/// warriors whose `;assert` evaluates to 0 against the resolved
/// symbol table and warriors whose instruction count exceeds
/// MAXLENGTH, matching pmars.
///
/// | corpus    | total | match | disagree | dmars_only | pmars_only | both_reject |
/// |-----------|------:|------:|---------:|-----------:|-----------:|------------:|
/// | 94        |  1097 |  1042 |        0 |          0 |         55 |           0 |
/// | icws64    |   475 |   445 |        0 |          0 |          0 |          30 |
/// | lp        |   145 |    68 |        2 |          0 |         11 |          64 |
/// | nano      |   496 |   164 |        0 |          0 |          1 |         331 |
/// | odd       |  1155 |  1071 |        4 |          0 |         38 |          42 |
/// | psptop50  |    52 |    46 |        0 |          0 |          6 |           0 |
/// | tiny      |   435 |   134 |        2 |          0 |          7 |         292 |
/// | x         |   214 |    58 |        0 |          0 |          3 |         153 |
///
/// Aggregate agreement (match + both_reject) is **3940 / 4069 = 96.8%**.
/// `dmars_only` is now zero across every corpus — every warrior
/// pmars rejects, dmars also rejects.
///
/// The remaining gap of 121 `pmars_only` cases is dmars feature
/// work (forward-ref EQU in FOR counts, label-EQU-on-same-line, the
/// `}` / `{` operand-mode sigils on operand boundaries, single-letter
/// register-style identifiers). The 8 `disagree` cases are real
/// correctness divergences for separate triage.
///
/// Floor goes up when feature work lands; ceiling goes down when bugs
/// are fixed. Either move is intentional and pairs with a code change.
struct Baseline {
    match_floor: usize,
    disagree_ceiling: usize,
}

const BASELINE_94: Baseline = Baseline {
    match_floor: 1042,
    disagree_ceiling: 0,
};
const BASELINE_ICWS64: Baseline = Baseline {
    match_floor: 445,
    disagree_ceiling: 0,
};
const BASELINE_LP: Baseline = Baseline {
    match_floor: 68,
    disagree_ceiling: 2,
};
const BASELINE_NANO: Baseline = Baseline {
    match_floor: 164,
    disagree_ceiling: 0,
};
const BASELINE_ODD: Baseline = Baseline {
    match_floor: 1071,
    disagree_ceiling: 4,
};
const BASELINE_PSPTOP50: Baseline = Baseline {
    match_floor: 46,
    disagree_ceiling: 0,
};
const BASELINE_TINY: Baseline = Baseline {
    match_floor: 134,
    disagree_ceiling: 2,
};
const BASELINE_X: Baseline = Baseline {
    match_floor: 58,
    disagree_ceiling: 0,
};

fn check(corpus: &str, counts: Counts, baseline: Baseline) {
    if counts.disagree > baseline.disagree_ceiling {
        let detail = if counts.disagreements.is_empty() {
            String::new()
        } else {
            format!(
                "\nfirst {} shown:\n{}",
                counts.disagreements.len(),
                counts.disagreements.join("\n"),
            )
        };
        panic!(
            "[{corpus}] {} both-accept disagreement(s) exceeds the pinned \
             ceiling of {}; new correctness divergence has appeared. \
             Investigate before raising the ceiling.{detail}",
            counts.disagree, baseline.disagree_ceiling,
        );
    }
    assert!(
        counts.matched >= baseline.match_floor,
        "[{corpus}] match count {} fell below the pinned floor {}; \
         pmars-parity has regressed. Investigate before lowering the \
         floor.",
        counts.matched,
        baseline.match_floor,
    );
}

#[test]
fn sweep_94() {
    check("94", sweep("94"), BASELINE_94);
}

#[test]
fn sweep_icws64() {
    check("icws64", sweep("icws64"), BASELINE_ICWS64);
}

#[test]
fn sweep_lp() {
    check("lp", sweep("lp"), BASELINE_LP);
}

#[test]
fn sweep_nano() {
    check("nano", sweep("nano"), BASELINE_NANO);
}

#[test]
fn sweep_odd() {
    check("odd", sweep("odd"), BASELINE_ODD);
}

#[test]
fn sweep_psptop50() {
    check("psptop50", sweep("psptop50"), BASELINE_PSPTOP50);
}

#[test]
fn sweep_tiny() {
    check("tiny", sweep("tiny"), BASELINE_TINY);
}

#[test]
fn sweep_x() {
    check("x", sweep("x"), BASELINE_X);
}
