//! End-to-end validation that every assembled instruction in the
//! corpus carries a `source_line` within its file's line count. This
//! is the guard-rail for M1.1/M1.2 — source mapping must stay valid
//! through every feature of the preprocessor (EQU, FOR, nested FOR,
//! macro-as-instruction, …) that the test warriors exercise.

mod common;

use common::warriors_dir;

fn check(warrior: &str) {
    let path = warriors_dir().join(format!("{warrior}.red"));
    let source = std::fs::read_to_string(&path).unwrap();
    let line_count = source.lines().count() as u32;
    let listing = dmars::asm::assemble(&source).unwrap();
    for (idx, inst) in listing.instructions.iter().enumerate() {
        let Some(n) = inst.source_line else {
            panic!("{warrior}: instruction {idx} has no source_line");
        };
        assert!(
            n >= 1 && n <= line_count,
            "{warrior}: instruction {idx} source_line {n} out of range 1..={line_count}",
        );
    }
}

#[test]
fn aeka() {
    check("aeka");
}

#[test]
fn flashpaper() {
    check("flashpaper");
}

#[test]
fn rave() {
    check("rave");
}

#[test]
fn validate() {
    check("validate");
}

#[test]
fn test_eval() {
    check("test_eval");
}

#[test]
fn pspace() {
    check("pspace");
}
