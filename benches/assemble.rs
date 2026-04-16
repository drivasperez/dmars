//! End-to-end assembly benchmarks: DMARS (in-process) vs pmars (subprocess).
//!
//! Two axes:
//!   * Per-warrior: each of the six curated warriors, one bench-iteration
//!     per invocation. DMARS timings are algorithmic cost only; pmars
//!     timings include process spawn. This is the realistic CLI-tool
//!     comparison — what a user sees when assembling one file at a time.
//!   * Whole-corpus throughput: DMARS loops through 503 warriors in one
//!     process; pmars processes them in batches of 20 (its MAXWARRIOR cap
//!     is ~36). Amortises spawn cost.
//!
//! Run with `cargo bench --bench assemble`.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::hint::black_box;
use std::path::PathBuf;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use dmars::asm;

#[path = "shared/mod.rs"]
mod shared;
use shared::{
    PMARS_BATCH_SIZE, corpus_paths, corpus_sources, curated_paths, curated_sources,
    ensure_pmars_built, pmars_bin, run_pmars_batch,
};

fn single_warrior(c: &mut Criterion) {
    ensure_pmars_built();
    let sources = curated_sources();
    let paths = curated_paths();

    let mut group = c.benchmark_group("single_warrior");
    // pmars spawns are slow (~10ms each); shrink sample size so the bench
    // completes in a reasonable wall-clock budget.
    group.sample_size(30);

    for ((name, source), path) in sources.iter().zip(&paths) {
        group.throughput(Throughput::Bytes(source.len() as u64));

        group.bench_with_input(BenchmarkId::new("dmars", name), source, |b, s| {
            b.iter(|| asm::assemble(black_box(s)).expect("assemble"))
        });

        group.bench_with_input(BenchmarkId::new("pmars", name), path, |b, p| {
            b.iter(|| {
                use std::process::{Command, Stdio};
                let _ = Command::new(pmars_bin())
                    .args(["-A", "-r", "2"])
                    .arg(black_box(p))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .expect("pmars");
            })
        });
    }
    group.finish();
}

fn corpus_throughput(c: &mut Criterion) {
    ensure_pmars_built();
    let sources = corpus_sources();
    let paths = corpus_paths();
    let total_bytes: u64 = sources.iter().map(|s| s.len() as u64).sum();

    let mut group = c.benchmark_group("corpus_throughput");
    group.sample_size(10);
    group.throughput(Throughput::Bytes(total_bytes));

    group.bench_function("dmars_503_in_process", |b| {
        b.iter(|| {
            for src in &sources {
                let _ = asm::assemble(black_box(src));
            }
        })
    });

    // Pre-chunk paths so the timed region is just the spawn loop, not
    // slicing work.
    let batched: Vec<Vec<PathBuf>> = paths
        .chunks(PMARS_BATCH_SIZE)
        .map(|c| c.to_vec())
        .collect();
    group.bench_function("pmars_503_batched_20_per_spawn", |b| {
        b.iter(|| {
            for chunk in &batched {
                let refs: Vec<&std::path::Path> = chunk.iter().map(|p| p.as_path()).collect();
                run_pmars_batch(black_box(&refs));
            }
        })
    });

    group.finish();
}

criterion_group!(benches, single_warrior, corpus_throughput);
criterion_main!(benches);
