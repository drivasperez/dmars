//! Integration tests for `dmars run -o trace` / `-o events`.
//!
//! Exercises the CLI end-to-end: argument parsing, trace dispatch,
//! event-stream shape. Uses the release-built binary (or the debug
//! one from `cargo test`).

use std::path::PathBuf;
use std::process::Command;

fn dmars_bin() -> PathBuf {
    // `CARGO_BIN_EXE_<name>` is set by cargo when running integration
    // tests; it points at the freshly-built binary.
    PathBuf::from(env!("CARGO_BIN_EXE_dmars"))
}

fn warriors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("warriors")
}

fn run(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(dmars_bin())
        .args(args)
        .output()
        .expect("invoke dmars");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn events_mode_emits_ndjson_with_all_event_types() {
    let w = warriors_dir().join("flashpaper.red").display().to_string();
    let (ok, stdout, _) = run(&[
        "run",
        &w,
        &warriors_dir().join("aeka.red").display().to_string(),
        "-r",
        "1",
        "--position",
        "3000",
        "-o",
        "events",
        "--trace-max-cycles",
        "5",
    ]);
    assert!(ok, "dmars run -o events failed");

    // Every line must be a JSON object (starts with `{`).
    for line in stdout.lines() {
        assert!(line.starts_with('{'), "non-JSON line: {line:?}");
    }
    // At minimum: 2 loaded + some steps + a summary.
    assert!(stdout.contains(r#""type":"loaded""#));
    assert!(stdout.contains(r#""type":"step""#));
    assert!(stdout.contains(r#""type":"summary""#));
    // trace-max-cycles=5 → exactly 5 step lines.
    let steps = stdout.matches(r#""type":"step""#).count();
    assert_eq!(steps, 5, "expected 5 step events, got {steps}: {stdout}");
}

#[test]
fn pretty_trace_contains_core_dump_and_summary() {
    let w = warriors_dir().join("aeka.red").display().to_string();
    let (ok, stdout, _) = run(&[
        "run",
        &w,
        &warriors_dir().join("flashpaper.red").display().to_string(),
        "-r",
        "1",
        "--position",
        "500",
        "-o",
        "trace",
        "--trace-max-cycles",
        "2",
        "--trace-cells",
        "8",
    ]);
    assert!(ok, "dmars run -o trace failed");
    assert!(stdout.contains("core[0..8]:"), "no core dump: {stdout}");
    assert!(stdout.contains("execution:"), "no execution header: {stdout}");
    assert!(stdout.contains("summary:"), "no summary: {stdout}");
    // Each step line should include a disassembled opcode.
    assert!(stdout.contains("cycle "), "no cycle lines: {stdout}");
}

#[test]
fn break_on_pc_halts_before_completion() {
    // Imp at PC 0 writes to PC 1, then runs PC 1, then PC 2... with a
    // 4-cell core we'll wrap quickly; a breakpoint at PC 0 on the
    // second visit fires.
    let w = warriors_dir().join("aeka.red").display().to_string();
    let (ok, stdout, _) = run(&[
        "run",
        &w,
        "-r",
        "1",
        "-o",
        "events",
        "-s",
        "8000",
        "-c",
        "2000",
        "--break-on-pc",
        "10:0",
    ]);
    assert!(ok, "dmars run with breakpoint failed");
    // Breakpoint event emitted.
    assert!(
        stdout.contains(r#""type":"breakpoint""#),
        "no breakpoint event: {stdout}"
    );
    // Breakpoint event references warrior 0 and pc=10.
    assert!(
        stdout.contains(r#""warrior":0,"pc":10"#),
        "breakpoint not on W0/pc=10: {stdout}"
    );
}

#[test]
fn trace_warrior_filter_suppresses_other_steps() {
    let imp = warriors_dir().join("aeka.red").display().to_string();
    let (ok, stdout, _) = run(&[
        "run",
        &imp,
        &warriors_dir().join("flashpaper.red").display().to_string(),
        "-r",
        "1",
        "--position",
        "3000",
        "-o",
        "events",
        "--trace-warrior",
        "0",
        "--trace-max-cycles",
        "3",
    ]);
    assert!(ok);
    // Only warrior 0 step events.
    assert!(stdout.contains(r#""warrior":0,"pc":"#), "no W0 steps: {stdout}");
    assert!(
        !stdout.contains(r#""type":"step","cycle":0,"warrior":1"#),
        "W1 step events leaked past filter: {stdout}"
    );
}

#[test]
fn break_on_pc_rejects_out_of_range_warrior() {
    let w = warriors_dir().join("aeka.red").display().to_string();
    let (ok, _, stderr) = run(&[
        "run",
        &w,
        "-r",
        "1",
        "-o",
        "events",
        "--break-on-pc",
        "5:9",
    ]);
    assert!(!ok, "expected failure for out-of-range warrior id");
    assert!(
        stderr.contains("out of range") || stderr.contains("loaded"),
        "expected helpful error, got stderr={stderr:?}"
    );
}
