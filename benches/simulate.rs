//! Simulator benchmarks: dmars (in-process Battle) vs pmars (subprocess
//! `-b -r N -F pos`). Two axes:
//!
//!   * Per-pair single battle (aeka vs flashpaper, one round, fixed pos).
//!     Both measurements include warrior assembly to keep the playing
//!     field even — otherwise the dmars side would benefit from
//!     pre-assembled state pmars can't reuse.
//!   * Many-battles batch: cross-product of curated-pair × positions,
//!     summed in a single iteration. Amortises pmars's spawn cost.
//!
//! Run with `cargo bench --bench simulate`.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::hint::black_box;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use dmars::asm::{self, listing::ListingOutput};
use dmars::sim::{Battle, PSpace};

#[path = "shared/mod.rs"]
mod shared;
use shared::{ensure_pmars_built, pmars_bin, repo_root};

const PAIRS: &[(&str, &str)] = &[
    ("aeka", "flashpaper"),
    ("aeka", "rave"),
    ("flashpaper", "rave"),
    ("rave", "flashpaper"),
    ("validate", "aeka"),
];

const POSITIONS: &[u32] = &[100, 1000, 4000, 7000];

fn warrior_path(name: &str) -> PathBuf {
    repo_root().join("warriors").join(format!("{name}.red"))
}

fn assemble(name: &str) -> ListingOutput {
    let src = std::fs::read_to_string(warrior_path(name)).expect("read warrior");
    asm::assemble(&src).expect("assemble warrior")
}

/// Run one round of dmars on the given pre-assembled warriors. Returns
/// nothing; the bench just measures wall-clock.
fn run_dmars_round(w1: &ListingOutput, w2: &ListingOutput, position: u32) {
    let mut battle = Battle::with_pspaces(8000, 80000, 8000, 500, Vec::new());
    battle.load(None, w1, 0, 100).expect("load w1");
    battle.load(None, w2, position, 100).expect("load w2");
    let _ = black_box(battle.run());
}

/// Spawn pmars to run one round in brief mode at a fixed position.
fn run_pmars_round(p1: &std::path::Path, p2: &std::path::Path, position: u32) {
    let _ = Command::new(pmars_bin())
        .args(["-b", "-r", "1", "-F"])
        .arg(position.to_string())
        .arg(p1)
        .arg(p2)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("invoke pmars");
}

fn single_battle(c: &mut Criterion) {
    ensure_pmars_built();
    let mut group = c.benchmark_group("single_battle");
    // pmars spawn dominates at ~10ms/run; keep the sample size modest.
    group.sample_size(40);

    for (w1, w2) in PAIRS {
        let l1 = assemble(w1);
        let l2 = assemble(w2);
        let p1 = warrior_path(w1);
        let p2 = warrior_path(w2);
        let position: u32 = 4000;
        let id = format!("{w1}_vs_{w2}");

        group.bench_with_input(
            BenchmarkId::new("dmars", &id),
            &(&l1, &l2, position),
            |b, (l1, l2, pos)| b.iter(|| run_dmars_round(l1, l2, *pos)),
        );

        group.bench_with_input(
            BenchmarkId::new("pmars", &id),
            &(p1.clone(), p2.clone(), position),
            |b, (p1, p2, pos)| b.iter(|| run_pmars_round(p1, p2, *pos)),
        );
    }

    group.finish();
}

fn many_battles(c: &mut Criterion) {
    ensure_pmars_built();
    let mut group = c.benchmark_group("many_battles");
    group.sample_size(15);

    // Pre-assemble all curated warriors once so the dmars timing isn't
    // dominated by re-assembly per iteration.
    let listings: std::collections::HashMap<&'static str, ListingOutput> = PAIRS
        .iter()
        .flat_map(|(a, b)| [*a, *b])
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .map(|name| (name, assemble(name)))
        .collect();
    let paths: std::collections::HashMap<&'static str, PathBuf> = PAIRS
        .iter()
        .flat_map(|(a, b)| [*a, *b])
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .map(|name| (name, warrior_path(name)))
        .collect();

    let total_battles = (PAIRS.len() * POSITIONS.len()) as u64;
    group.throughput(criterion::Throughput::Elements(total_battles));

    group.bench_function("dmars_grid", |b| {
        b.iter(|| {
            let mut pspaces: Vec<PSpace> = Vec::new();
            for (w1, w2) in PAIRS {
                let l1 = &listings[w1];
                let l2 = &listings[w2];
                for &pos in POSITIONS {
                    let mut battle = Battle::with_pspaces(
                        8000,
                        80000,
                        8000,
                        500,
                        std::mem::take(&mut pspaces),
                    );
                    battle.load(None, l1, 0, 100).expect("load");
                    battle.load(None, l2, pos, 100).expect("load");
                    let _ = black_box(battle.run());
                    pspaces = battle.into_pspaces();
                    pspaces.clear(); // independent battles per (pair, pos) cell
                }
            }
        })
    });

    group.bench_function("pmars_grid", |b| {
        b.iter(|| {
            for (w1, w2) in PAIRS {
                let p1 = &paths[w1];
                let p2 = &paths[w2];
                for &pos in POSITIONS {
                    run_pmars_round(p1, p2, pos);
                }
            }
        })
    });

    group.finish();
}

criterion_group!(benches, single_battle, many_battles);
criterion_main!(benches);
