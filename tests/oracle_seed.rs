//! pmars `-f` (checksum-seeded positioning) parity.
//!
//! pmars seeds the positioning RNG with `rng(checksum_warriors())`
//! when invoked with `-f` (sim.c:324). The checksum is a deterministic
//! hash over every warrior's assembled bytes (sim.c:186). Matching
//! pmars bit-for-bit means encoding each instruction into the same
//! packed opcode/mode bytes and XOR-accumulating in the same order.
//!
//! These tests run the same warrior pair through both `pmars -b -f`
//! and dmars's in-process checksum-seeded driver and assert the
//! tallies agree across several round counts.

mod common;

use std::path::PathBuf;

use common::{run_dmars_battle_checksum_seed, run_pmars_battle_checksum_seed, warriors_dir};

fn warrior(name: &str) -> PathBuf {
    warriors_dir().join(format!("{name}.red"))
}

fn compare(w1: &str, w2: &str, rounds: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let warriors = [p1.as_path(), p2.as_path()];
    let pmars = run_pmars_battle_checksum_seed(rounds, &warriors);
    let dmars = run_dmars_battle_checksum_seed(rounds, &warriors);
    assert_eq!(
        dmars, pmars,
        "{w1} vs {w2} rounds={rounds} -f: dmars={dmars} pmars={pmars}"
    );
}

#[test]
fn aeka_vs_rave_f_r10() {
    compare("aeka", "rave", 10);
}
#[test]
fn rave_vs_flashpaper_f_r10() {
    compare("rave", "flashpaper", 10);
}
#[test]
fn flashpaper_vs_aeka_f_r10() {
    compare("flashpaper", "aeka", 10);
}
#[test]
fn validate_vs_aeka_f_r20() {
    compare("validate", "aeka", 20);
}
#[test]
fn aeka_vs_flashpaper_f_r1() {
    compare("aeka", "flashpaper", 1);
}
#[test]
fn rave_vs_aeka_f_r5() {
    compare("rave", "aeka", 5);
}
