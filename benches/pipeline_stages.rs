//! Pipeline-stage decomposition. For each curated warrior, time each phase
//! of the DMARS pipeline in isolation:
//!   * `lex`      — raw tokenisation
//!   * `normalize` — lex + line classification
//!   * `blocks`    — + block builder
//!   * `expand`    — + EQU/FOR expansion
//!   * `encode`    — full assemble (parse instructions, resolve labels)
//!
//! Useful for finding where time concentrates. Stages higher up cost
//! subsume the ones below — subtract successive bars to see per-stage
//! incremental work.
//!
//! Run with `cargo bench --bench pipeline_stages`.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use dmars::asm::encoder::Config;
use dmars::asm::preprocessor::block_builder::build_blocks;
use dmars::asm::preprocessor::expander;
use dmars::asm::preprocessor::lexer::Lexer;
use dmars::asm::preprocessor::normalize::NormalizedWarriorFile;

#[path = "shared/mod.rs"]
mod shared;
use shared::curated_sources;

fn stage_benches(c: &mut Criterion) {
    let sources = curated_sources();
    let config = Config::default();

    let mut group = c.benchmark_group("pipeline_stages");

    for (name, source) in &sources {
        group.throughput(Throughput::Bytes(source.len() as u64));

        group.bench_with_input(BenchmarkId::new("lex", name), source, |b, s| {
            b.iter(|| {
                let mut lex = Lexer::new(black_box(s));
                lex.lex_to_end().unwrap();
                lex.tokens()
            })
        });

        group.bench_with_input(BenchmarkId::new("normalize", name), source, |b, s| {
            b.iter(|| {
                let mut lex = Lexer::new(black_box(s));
                lex.lex_to_end().unwrap();
                let tokens = lex.tokens();
                NormalizedWarriorFile::from_tokens(tokens).unwrap()
            })
        });

        group.bench_with_input(BenchmarkId::new("blocks", name), source, |b, s| {
            b.iter(|| {
                let mut lex = Lexer::new(black_box(s));
                lex.lex_to_end().unwrap();
                let tokens = lex.tokens();
                let norm = NormalizedWarriorFile::from_tokens(tokens.clone()).unwrap();
                build_blocks(&tokens, norm.lines(), s).unwrap()
            })
        });

        let predefined = config.predefined();
        group.bench_with_input(BenchmarkId::new("expand", name), source, |b, s| {
            b.iter(|| {
                let mut lex = Lexer::new(black_box(s));
                lex.lex_to_end().unwrap();
                let tokens = lex.tokens();
                let norm = NormalizedWarriorFile::from_tokens(tokens.clone()).unwrap();
                let blocks = build_blocks(&tokens, norm.lines(), s).unwrap();
                expander::expand_with_predefined(
                    s,
                    &blocks,
                    &tokens,
                    norm.lines(),
                    &predefined,
                )
                .unwrap()
            })
        });

        group.bench_with_input(BenchmarkId::new("encode", name), source, |b, s| {
            b.iter(|| dmars::asm::assemble(black_box(s)).unwrap())
        });
    }

    group.finish();
}

criterion_group!(benches, stage_benches);
criterion_main!(benches);
