//! Smoke tests for the in-process pmars oracle FFI.
//!
//! These tests only run under `--features oracle-pmars`; the build
//! machinery for the static lib + shim is gated behind that feature.
//!
//! The goal of the first test is to confirm the ceremony works at all
//! — we can call the shim, pmars doesn't crash the Rust process, and
//! the captured listing looks approximately right. The second test
//! exercises the *state-reset* contract: calling twice on the same
//! input must produce byte-identical output, because any leaked
//! global would show up as non-determinism between calls.

#![cfg(feature = "oracle-pmars")]

use std::io::Write;

fn run_once(source: &str) -> String {
    let mut input = tempfile::NamedTempFile::new().expect("input tempfile");
    input.write_all(source.as_bytes()).expect("write input");
    let input_path = input.path().to_path_buf();

    let output = tempfile::NamedTempFile::new().expect("output tempfile");
    let output_path = output.path().to_path_buf();

    dmars::oracle::assemble_listing(&input_path, &output_path).expect("oracle call");

    std::fs::read_to_string(&output_path).expect("read output")
}

#[test]
fn assembles_imp() {
    // One of the smallest valid warriors in the corpus.
    let source = "\
        ;redcode\n\
        ;name Imp\n\
        MOV 0, 1\n\
        END\n\
    ";
    let listing = run_once(source);
    // pmars's `-A` output always includes an END directive; the
    // minimum useful assertion is that the assembly produced something
    // with the opcode we expect. Keep this loose — exact formatting
    // is the oracle_compare tests' job.
    assert!(
        listing.contains("MOV") && listing.contains("END"),
        "listing did not contain MOV/END: {listing:?}"
    );
}

#[test]
fn repeated_calls_are_deterministic() {
    // Guard against global-state leaks between calls. If any pmars
    // global survives across `pm_oracle_reset` and changes behaviour,
    // this test trips. It's the load-bearing contract the shim has to
    // uphold before we wire the fuzzer in.
    let source = "\
        ;redcode\n\
        MOV $0, $1\n\
        ADD #4, $2\n\
        END\n\
    ";
    let a = run_once(source);
    let b = run_once(source);
    let c = run_once(source);
    assert_eq!(a, b, "call 1 vs 2 diverged");
    assert_eq!(b, c, "call 2 vs 3 diverged");
}
