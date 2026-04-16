//! Head-to-head: run DMARS and pmars on each warrior, diff their parsed
//! listings, fail if they disagree.
//!
//! This is the ratchet: when everything matches, we've achieved pmars
//! byte-compatibility for that warrior. Warriors whose assembly depends on
//! features DMARS hasn't implemented yet (EQU, FOR, `&&` concat, …) fail
//! loudly rather than silently skipping — so the coverage level is
//! transparent. Mark any intentionally-broken warrior with `#[ignore]` until
//! the missing feature lands.

mod common;

use common::{parse_listing, run_pmars_listing, warriors_dir};

fn compare_for(warrior: &str) {
    let path = warriors_dir().join(format!("{warrior}.red"));
    let pmars_raw = run_pmars_listing(&path);
    let pmars = parse_listing(&pmars_raw);

    let source = std::fs::read_to_string(&path).expect("read warrior");
    let dmars = match dmars::asm::assemble(&source) {
        Ok(listing) => listing,
        Err(e) => panic!("DMARS failed to assemble {warrior}: {e}"),
    };

    // Normalise pmars's ORG form (Symbolic in `-r 0`, Numeric in `-A`) to
    // the DMARS-native Numeric form so a warrior that happens to use a
    // label-valued ORG doesn't trip over representation differences.
    // (pmars already emits Numeric in `-A` mode — this stays a no-op
    //  today but documents the contract for future changes.)

    // Compare instructions field-by-field. We ignore `label` because
    // DMARS populates it from the first pending label whereas pmars's
    // `-A` output strips labels entirely.
    assert_eq!(
        dmars.org, pmars.org,
        "{warrior}: ORG differs (dmars={:?}, pmars={:?})",
        dmars.org, pmars.org
    );
    assert_eq!(
        dmars.instructions.len(),
        pmars.instructions.len(),
        "{warrior}: instruction count differs ({} vs {})",
        dmars.instructions.len(),
        pmars.instructions.len()
    );
    for (i, (d, p)) in dmars.instructions.iter().zip(&pmars.instructions).enumerate() {
        assert_eq!(d.opcode, p.opcode, "{warrior}[{i}]: opcode");
        assert_eq!(d.modifier, p.modifier, "{warrior}[{i}]: modifier");
        assert_eq!(d.a_mode, p.a_mode, "{warrior}[{i}]: a_mode");
        assert_eq!(d.a_value, p.a_value, "{warrior}[{i}]: a_value");
        assert_eq!(d.b_mode, p.b_mode, "{warrior}[{i}]: b_mode");
        assert_eq!(d.b_value, p.b_value, "{warrior}[{i}]: b_value");
    }
}

#[test]
fn validate() {
    compare_for("validate");
}

#[test]
fn test_eval() {
    compare_for("test_eval");
}

#[test]
#[ignore = "needs EQU support in expander"]
fn rave() {
    compare_for("rave");
}

#[test]
#[ignore = "needs EQU support in expander"]
fn pspace() {
    compare_for("pspace");
}

#[test]
#[ignore = "needs EQU + FOR support in expander"]
fn flashpaper() {
    compare_for("flashpaper");
}

#[test]
#[ignore = "needs EQU + FOR + `&&` concat support in expander"]
fn aeka() {
    compare_for("aeka");
}
