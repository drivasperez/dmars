//! pmars `-R` / `-W` (read/write limit window) parity.
//!
//! Scope: symmetric limits only. When `read_limit != write_limit`,
//! pmars tracks read- and write-folded operand addresses separately
//! (sim.c:540-541); we haven't ported that yet and `dmars run` errors
//! if the user tries to set them differently.
//!
//! Strategy: compare tallies against pmars across the curated 5-warrior
//! set at a handful of positions with tight limits (500–2000), where
//! the fold window is small enough to change scan behaviour noticeably.

mod common;

use std::path::PathBuf;

use common::{run_dmars_battle_with, run_pmars_battle_with, warriors_dir};

fn warrior(name: &str) -> PathBuf {
    warriors_dir().join(format!("{name}.red"))
}

fn compare_with_limit(w1: &str, w2: &str, position: u32, rounds: u32, limit: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let warriors = [p1.as_path(), p2.as_path()];
    let pmars = run_pmars_battle_with(rounds, position, &warriors, Some(limit));
    let dmars = run_dmars_battle_with(rounds, position, &warriors, Some(limit));
    assert_eq!(
        dmars, pmars,
        "{w1} vs {w2} @ F={position} rounds={rounds} -R {limit}: dmars={dmars} pmars={pmars}"
    );
}

#[test]
fn aeka_vs_flashpaper_r1000() {
    compare_with_limit("aeka", "flashpaper", 3000, 1, 1000);
}
#[test]
fn aeka_vs_flashpaper_r2000() {
    compare_with_limit("aeka", "flashpaper", 3000, 1, 2000);
}
#[test]
fn aeka_vs_flashpaper_r500_r5() {
    compare_with_limit("aeka", "flashpaper", 3000, 5, 500);
}
#[test]
fn rave_vs_aeka_r1000() {
    compare_with_limit("rave", "aeka", 3000, 1, 1000);
}
#[test]
fn rave_vs_flashpaper_r2000_r3() {
    compare_with_limit("rave", "flashpaper", 5000, 3, 2000);
}
#[test]
fn validate_vs_aeka_r4000() {
    compare_with_limit("validate", "aeka", 1500, 1, 4000);
}
#[test]
fn flashpaper_vs_aeka_r800_r5() {
    compare_with_limit("flashpaper", "aeka", 2500, 5, 800);
}
