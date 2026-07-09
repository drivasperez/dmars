//! Head-to-head battle outcomes: run dmars and pmars on the same fixed
//! starting positions and assert the W/L/T tally matches.
//!
//! Each `compare(w1, w2, position)` runs both simulators with one round at
//! the given `-F <position>`. With positions fixed, both implementations
//! are deterministic; any divergence is a real semantic bug worth chasing.
//!
//! 140/144 of the curated (pair × position) cases agree as of M3 landing.
//! The four known divergences are encoded as `#[ignore]` tests below with
//! brief diagnostic notes — re-enable them as the simulator ratchets.

mod common;

use std::path::PathBuf;

use common::{run_dmars_battle, run_pmars_battle, warriors_dir};

fn warrior(name: &str) -> PathBuf {
    warriors_dir().join(format!("{name}.red"))
}

fn compare(w1: &str, w2: &str, position: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let warriors = [p1.as_path(), p2.as_path()];
    let pmars = run_pmars_battle(1, position, &warriors);
    let dmars = run_dmars_battle(1, position, &warriors);
    assert_eq!(
        dmars, pmars,
        "{w1} vs {w2} @ pos={position}: dmars={dmars} pmars={pmars}"
    );
}

// --- aeka vs flashpaper: all 12 positions agree ---

#[test]
fn aeka_vs_flashpaper_p100() {
    compare("aeka", "flashpaper", 100);
}
#[test]
fn aeka_vs_flashpaper_p1000() {
    compare("aeka", "flashpaper", 1000);
}
#[test]
fn aeka_vs_flashpaper_p4000() {
    compare("aeka", "flashpaper", 4000);
}
#[test]
fn aeka_vs_flashpaper_p7000() {
    compare("aeka", "flashpaper", 7000);
}

// --- aeka vs rave ---

#[test]
fn aeka_vs_rave_p100() {
    compare("aeka", "rave", 100);
}
#[test]
fn aeka_vs_rave_p1000() {
    compare("aeka", "rave", 1000);
}
#[test]
fn aeka_vs_rave_p4000() {
    compare("aeka", "rave", 4000);
}

// --- flashpaper vs rave (was the M3 first divergence; MOV.I fix repaired) ---

#[test]
fn flashpaper_vs_rave_p100() {
    compare("flashpaper", "rave", 100);
}
#[test]
fn flashpaper_vs_rave_p1500() {
    compare("flashpaper", "rave", 1500);
}
#[test]
fn flashpaper_vs_rave_p3000() {
    compare("flashpaper", "rave", 3000);
}

// --- rave vs flashpaper ---

#[test]
fn rave_vs_flashpaper_p100() {
    compare("rave", "flashpaper", 100);
}
#[test]
fn rave_vs_flashpaper_p3000() {
    compare("rave", "flashpaper", 3000);
}
#[test]
fn rave_vs_flashpaper_p7800() {
    compare("rave", "flashpaper", 7800);
}

// --- validate vs aeka: validate is an ICWS88 compliance probe; pmars '94
//     and dmars both interpret CMP as skip-if-equal, so validate self-
//     destructs in both. Outcomes still agree across these positions. ---

#[test]
fn validate_vs_aeka_p100() {
    compare("validate", "aeka", 100);
}
#[test]
fn validate_vs_aeka_p3000() {
    compare("validate", "aeka", 3000);
}
#[test]
fn validate_vs_aeka_p7800() {
    compare("validate", "aeka", 7800);
}

// --- flashpaper vs aeka ---

#[test]
fn flashpaper_vs_aeka_p100() {
    compare("flashpaper", "aeka", 100);
}
#[test]
fn flashpaper_vs_aeka_p4000() {
    compare("flashpaper", "aeka", 4000);
}

// --- PSPACE: pspace.red uses LDP/STP and runs with -r 2 (pmars test
//     harness default). The 11/12 fixed positions that agree with pmars
//     exercise the PSPACE init, last_result update at end-of-round, and
//     the LDP/STP indexing semantics. ---

fn compare_rounds(w1: &str, w2: &str, position: u32, rounds: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let warriors = [p1.as_path(), p2.as_path()];
    let pmars = run_pmars_battle(rounds, position, &warriors);
    let dmars = run_dmars_battle(rounds, position, &warriors);
    assert_eq!(
        dmars, pmars,
        "{w1} vs {w2} @ pos={position} rounds={rounds}: dmars={dmars} pmars={pmars}"
    );
}

#[test]
fn pspace_vs_aeka_p100() {
    compare_rounds("pspace", "aeka", 100, 2);
}
#[test]
fn pspace_vs_aeka_p4000() {
    compare_rounds("pspace", "aeka", 4000, 2);
}
#[test]
fn pspace_vs_flashpaper_p100() {
    compare_rounds("pspace", "flashpaper", 100, 2);
}
#[test]
fn pspace_vs_flashpaper_p7000() {
    compare_rounds("pspace", "flashpaper", 7000, 2);
}
#[test]
fn pspace_vs_rave_p100() {
    compare_rounds("pspace", "rave", 100, 2);
}
#[test]
fn pspace_vs_rave_p4000() {
    compare_rounds("pspace", "rave", 4000, 2);
}

// --- Multi-round battles. These exercise pmars's per-round seed-driven
// position rotation AND the starter-warrior rotation. A warrior that's
// position 1 in round 1 will be in some rng-derived position in round 2,
// and the round-robin will start from warrior 1 instead of warrior 0. ---

#[test]
fn aeka_vs_flashpaper_p250_r5() {
    compare_rounds("aeka", "flashpaper", 250, 5);
}
#[test]
fn aeka_vs_rave_p5000_r5() {
    compare_rounds("aeka", "rave", 5000, 5);
}
#[test]
fn rave_vs_aeka_p3000_r5() {
    compare_rounds("rave", "aeka", 3000, 5);
}
#[test]
fn flashpaper_vs_aeka_p1500_r5() {
    compare_rounds("flashpaper", "aeka", 1500, 5);
}
#[test]
fn validate_vs_pspace_p100_r10() {
    compare_rounds("validate", "pspace", 100, 10);
}
#[test]
fn pspace_vs_aeka_p3000_r10() {
    compare_rounds("pspace", "aeka", 3000, 10);
}

// --- Previously-ignored cases, all unblocked by fixing
// `Cell::INITIAL`'s addressing modes ($ direct, not # immediate) to match
// pmars's `INITIALINST`. validate.red's CMP.I probes the uninitialised
// cells; the mode mismatch was triggering its autodestruct path. ---

#[test]
fn flashpaper_vs_validate_p5000() {
    compare("flashpaper", "validate", 5000);
}

#[test]
fn rave_vs_aeka_p250() {
    compare("rave", "aeka", 250);
}

#[test]
fn rave_vs_aeka_p500() {
    compare("rave", "aeka", 500);
}

#[test]
fn validate_vs_flashpaper_p3000() {
    compare("validate", "flashpaper", 3000);
}

// --- PIN sharing: `pina` and `pinb` declare `pin 42`, so pmars allocates
//     one cell array shared between them. `pinb` writes 777 into shared
//     cell 5 each round; from round 2 onward, `pina` reads it via LDP
//     (starter rotation puts W1 first) and dies because it sees the
//     partner's marker. Without PIN sharing, pina's private cell stays
//     at 0 and every round ties — so this test fails loudly if PIN
//     allocation regresses. ---

#[test]
fn pina_vs_pinb_p3000_r5() {
    compare_rounds("pina", "pinb", 3000, 5);
}
#[test]
fn pina_vs_pinb_p1000_r5() {
    compare_rounds("pina", "pinb", 1000, 5);
}
#[test]
fn pina_vs_pinb_p5500_r10() {
    compare_rounds("pina", "pinb", 5500, 10);
}

// --- 3-warrior battles: pmars's posit()/npos() positioning. Seed is
// derived from `-F <value> - separation`, same for both implementations.
// posit() advances the seed before placing each warrior; npos() is the
// sorted-then-shuffled backup when posit() can't satisfy the separation
// constraint. Multi-round cases exercise the cycle-redistribution-on-
// death path too (sim.c:1280). ---

fn compare_rounds_3w(w1: &str, w2: &str, w3: &str, position: u32, rounds: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let p3 = warrior(w3);
    let warriors = [p1.as_path(), p2.as_path(), p3.as_path()];
    let pmars = run_pmars_battle(rounds, position, &warriors);
    let dmars = run_dmars_battle(rounds, position, &warriors);
    assert_eq!(
        dmars, pmars,
        "{w1} vs {w2} vs {w3} @ F={position} rounds={rounds}: dmars={dmars} pmars={pmars}"
    );
}

#[test]
fn aeka_flashpaper_rave_p2000_r1() {
    compare_rounds_3w("aeka", "flashpaper", "rave", 2000, 1);
}
#[test]
fn aeka_flashpaper_rave_p2000_r5() {
    compare_rounds_3w("aeka", "flashpaper", "rave", 2000, 5);
}
#[test]
fn rave_aeka_flashpaper_p5000_r3() {
    compare_rounds_3w("rave", "aeka", "flashpaper", 5000, 3);
}

fn compare_rounds_4w(w1: &str, w2: &str, w3: &str, w4: &str, position: u32, rounds: u32) {
    let p1 = warrior(w1);
    let p2 = warrior(w2);
    let p3 = warrior(w3);
    let p4 = warrior(w4);
    let warriors = [p1.as_path(), p2.as_path(), p3.as_path(), p4.as_path()];
    let pmars = run_pmars_battle(rounds, position, &warriors);
    let dmars = run_dmars_battle(rounds, position, &warriors);
    assert_eq!(
        dmars, pmars,
        "{w1} {w2} {w3} {w4} @ F={position} rounds={rounds}: dmars={dmars} pmars={pmars}"
    );
}

#[test]
fn four_warrior_p500_r10() {
    compare_rounds_4w("aeka", "flashpaper", "rave", "validate", 500, 10);
}
