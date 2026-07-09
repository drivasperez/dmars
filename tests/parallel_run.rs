//! Integration tests for `dmars run --jobs`: parallel rounds must be
//! observationally identical to the serial path — same tally, same
//! per-round lines, same order — and battles that use P-space must
//! fall back to serial execution regardless of the flag (later rounds
//! read LDP state written by earlier ones).

use std::path::PathBuf;
use std::process::Command;

fn dmars_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_dmars"))
}

fn warrior(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("warriors")
        .join(format!("{name}.red"))
        .display()
        .to_string()
}

/// Run the binary, returning (stdout, stderr). Panics on failure.
fn run(args: &[&str]) -> (String, String) {
    let out = Command::new(dmars_bin())
        .args(args)
        .output()
        .expect("invoke dmars");
    assert!(
        out.status.success(),
        "dmars {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Serial (-j 1) and parallel (-j 8) runs of the same seeded battle
/// must produce byte-identical output: the tally on stdout and every
/// per-round line on stderr, in round order.
#[test]
fn parallel_rounds_match_serial_exactly() {
    let (v, a) = (warrior("validate"), warrior("aeka"));
    let args_base = ["run", "-f", "-r", "20", &v, &a];
    let serial = run(&[&args_base[..], &["-j", "1"]].concat());
    let parallel = run(&[&args_base[..], &["-j", "8"]].concat());
    assert_eq!(serial, parallel);
    // Sanity: the per-round lines are actually present and ordered.
    let round_lines: Vec<&str> = parallel
        .1
        .lines()
        .filter(|l| l.starts_with("round "))
        .collect();
    assert_eq!(round_lines.len(), 20);
    assert!(round_lines[0].starts_with("round 1/20:"));
    assert!(round_lines[19].starts_with("round 20/20:"));
}

/// Same check for fixed-position mode (pmars -F flavour).
#[test]
fn parallel_rounds_match_serial_with_position() {
    let (v, a) = (warrior("validate"), warrior("aeka"));
    let args_base = ["run", "--position", "4000", "-r", "12", &v, &a];
    let serial = run(&[&args_base[..], &["-j", "1"]].concat());
    let parallel = run(&[&args_base[..], &["-j", "8"]].concat());
    assert_eq!(serial, parallel);
}

/// P-space warriors (LDP/STP) thread state between rounds, so the
/// run must drop to serial no matter what --jobs says — and therefore
/// match an explicit -j 1 run exactly.
#[test]
fn pspace_warriors_fall_back_to_serial() {
    let (p, a) = (warrior("pspace"), warrior("aeka"));
    let args_base = ["run", "--position", "2000", "-r", "8", &p, &a];
    let serial = run(&[&args_base[..], &["-j", "1"]].concat());
    let parallel = run(&[&args_base[..], &["-j", "8"]].concat());
    assert_eq!(serial, parallel);
}
