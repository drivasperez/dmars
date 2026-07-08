//! pmars `-8` (ICWS'88) assembler parity.
//!
//! Two shapes of test:
//!   * Positive: an '88-legal warrior assembles under both dmars `-8`
//!     and pmars `-A -8`, and the parsed listings agree on opcode,
//!     operand modes, and operand values. Modifiers are omitted from
//!     the compare because pmars's `disasm.c` hides them under `-8`
//!     (two spaces instead of `.XY`) while dmars still populates the
//!     struct with the '94-equivalent default. The unit tests in
//!     `src/asm/encoder.rs` already cover default-modifier correctness.
//!   * Negative: a '94-only warrior is rejected by both sides. We
//!     shell out to pmars to confirm it also fails, then assert dmars's
//!     `Icws88` error variant matches.

mod common;

use std::path::PathBuf;

use common::{
    parse_listing, run_pmars_listing_icws88, run_pmars_listing_icws88_status, warriors_dir,
};
use dmars::asm::encoder::Config;
use dmars::asm::{AssembleError, assemble_with};

fn warrior(name: &str) -> PathBuf {
    warriors_dir().join(format!("{name}.red"))
}

fn icws88_config() -> Config {
    Config {
        icws88: true,
        ..Config::default()
    }
}

#[test]
fn dwarf88_assembles_identically() {
    let path = warrior("dwarf88");
    let raw = run_pmars_listing_icws88(&path);
    let pmars = parse_listing(&raw);

    let src = std::fs::read_to_string(&path).expect("read warrior");
    let dmars = assemble_with(&src, icws88_config()).expect("dmars -8 assemble");

    assert_eq!(
        dmars.org, pmars.org,
        "dwarf88 ORG differs: dmars={:?} pmars={:?}",
        dmars.org, pmars.org
    );
    assert_eq!(
        dmars.instructions.len(),
        pmars.instructions.len(),
        "dwarf88: instruction count differs ({} vs {})",
        dmars.instructions.len(),
        pmars.instructions.len()
    );
    for (i, (d, p)) in dmars
        .instructions
        .iter()
        .zip(&pmars.instructions)
        .enumerate()
    {
        assert_eq!(d.opcode, p.opcode, "dwarf88[{i}]: opcode");
        assert_eq!(d.a_mode, p.a_mode, "dwarf88[{i}]: a_mode");
        assert_eq!(d.a_value, p.a_value, "dwarf88[{i}]: a_value");
        assert_eq!(d.b_mode, p.b_mode, "dwarf88[{i}]: b_mode");
        assert_eq!(d.b_value, p.b_value, "dwarf88[{i}]: b_value");
        // `modifier` intentionally skipped: pmars hides it in -8
        // listings (disasm.c:64); dmars still stores the '94 default.
        // Unit tests in encoder.rs cover modifier correctness.
    }
}

#[test]
fn dwarf88_assembles_under_default_mode_too() {
    // '88-legal warriors must continue to assemble under the default
    // '94 mode without errors — the extra rules in '88 are a strict
    // subset. This guards against regressions where the validator
    // leaks outside the icws88=true branch.
    let path = warrior("dwarf88");
    let src = std::fs::read_to_string(&path).expect("read warrior");
    assemble_with(&src, Config::default()).expect("dwarf88 under default mode");
}

#[test]
fn rave_is_rejected_by_both_under_icws88() {
    // rave.red uses explicit `.f` modifiers and ORG. pmars -8 rejects
    // it ("Bad '88 format at token 'ORG'"); dmars must do the same.
    let path = warrior("rave");
    let (ok, out) = run_pmars_listing_icws88_status(&path);
    assert!(
        !ok || out.contains("Error") || out.contains("88"),
        "pmars -8 unexpectedly accepted rave.red:\n{out}"
    );

    let src = std::fs::read_to_string(&path).expect("read warrior");
    let err = assemble_with(&src, icws88_config()).unwrap_err();
    assert!(
        matches!(
            err,
            AssembleError::Encode(dmars::asm::encoder::EncodeError::Icws88(_))
        ),
        "expected Icws88 error, got {err:?}"
    );
}

#[test]
fn mov_with_immediate_b_rejected_under_icws88() {
    // Synthesize a tiny warrior that violates the F88ERR rule for MOV
    // (B-operand can't be '#'). Assert dmars errors.
    let src = "mov 1, #2\nend\n";
    let err = assemble_with(src, icws88_config()).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("B-operand") && msg.contains("ICWS'88"),
        "expected F88-style error, got {msg:?}"
    );
}
