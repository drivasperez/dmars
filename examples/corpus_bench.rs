//! Profile target: loads the full corpus once, then assembles it in a hot
//! loop so samply has enough samples to identify hotspots.
//!
//! Usage:
//!   cargo build --release --example corpus_bench
//!   samply record -- target/release/examples/corpus_bench 200
//!
//! The single argument is the number of iterations; default 100.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let iters: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(100);

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("warriors/corpus");
    let mut sources = Vec::new();
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|s| s.to_str()) == Some("red") {
                sources.push(fs::read_to_string(p).unwrap());
            }
        }
    }
    println!("loaded {} warriors", sources.len());

    let start = Instant::now();
    let mut ok = 0u64;
    for _ in 0..iters {
        for src in &sources {
            if dmars::asm::assemble(src).is_ok() {
                ok += 1;
            }
        }
    }
    let dt = start.elapsed();
    println!(
        "{iters} iters × {} warriors = {ok} assembles in {:.3}s ({:.1} µs/warrior)",
        sources.len(),
        dt.as_secs_f64(),
        dt.as_micros() as f64 / (iters as f64 * sources.len() as f64),
    );
}
