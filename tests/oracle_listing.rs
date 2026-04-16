//! Snapshot the parsed pmars `-r 0` listing for each warrior in `warriors/`.
//!
//! This is the ground truth we want DMARS to match. As DMARS learns to
//! assemble, we'll add a second snapshot per warrior ("dmars listing")
//! and assert the two are byte-equal.

mod common;

use std::path::Path;

use common::{parse_listing, run_pmars_listing, warriors_dir};

fn snapshot_for(warrior: &str) {
    let path = warriors_dir().join(format!("{warrior}.red"));
    let raw = run_pmars_listing(&path);
    let parsed = parse_listing(&raw);
    // Use structured form as the primary snapshot (stable across pmars
    // formatting changes); include the raw output as a secondary snapshot
    // so we can see verbatim what pmars emitted if we need to debug.
    insta::with_settings!({
        description => &format!("pmars -A -r 2 {}", Path::new("warriors").join(format!("{warrior}.red")).display()),
        snapshot_suffix => warrior,
    }, {
        insta::assert_debug_snapshot!("parsed", parsed);
        insta::assert_snapshot!("raw", raw);
    });
}

#[test]
fn validate() {
    snapshot_for("validate");
}

#[test]
fn test_eval() {
    snapshot_for("test_eval");
}

#[test]
fn aeka() {
    snapshot_for("aeka");
}

#[test]
fn flashpaper() {
    snapshot_for("flashpaper");
}

#[test]
fn pspace() {
    snapshot_for("pspace");
}

#[test]
fn rave() {
    snapshot_for("rave");
}
