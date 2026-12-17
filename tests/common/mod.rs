//! Shared helpers for integration tests that use pmars as an oracle.
//!
//! The vendored pmars source lives in `doc/pmars-0.9.4/`. `scripts/build-pmars.sh`
//! compiles it into `target/oracle/pmars`; this module wraps invocation and
//! parses its listing output into a structured form we can diff against DMARS.
//!
//! We invoke pmars with `-A -r 2`:
//! * `-A` emits ICWS'94 load-file format (numeric ORG, no labels, trailing `END`) —
//!   the canonical form for byte-level comparison.
//! * `-r 2` sets ROUNDS=2 so warriors like `pspace.red` whose `;assert ROUNDS > 1`
//!   clause would otherwise fail the default `-r 1`.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub fn repo_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        // CARGO_MANIFEST_DIR points at the crate root during tests.
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    })
    .as_path()
}

pub fn warriors_dir() -> PathBuf {
    repo_root().join("warriors")
}

/// Ensure pmars is built and return its path. First call per process does the
/// build (via the shell script); subsequent calls are no-ops because the
/// script is idempotent.
pub fn pmars_path() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let script = repo_root().join("scripts/build-pmars.sh");
        let status = Command::new(&script)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", script.display()));
        assert!(status.success(), "build-pmars.sh exited with {status}");
        repo_root().join("target/oracle/pmars")
    })
    .as_path()
}

/// pmars's brief-mode tally for a battle: per-warrior wins followed by
/// the tie count. Mirrors `Results: <wins...> <ties>` from `pmars -b`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tally {
    pub wins: Vec<u32>,
    pub ties: u32,
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for w in &self.wins {
            write!(f, "{w} ")?;
        }
        write!(f, "{}", self.ties)
    }
}

/// Run pmars in brief battle mode and return the tally.
pub fn run_pmars_battle(rounds: u32, position: u32, warriors: &[&Path]) -> Tally {
    run_pmars_battle_with(rounds, position, warriors, None)
}

/// Variant of [`run_pmars_battle`] that optionally passes
/// `-R <limit> -W <limit>` to exercise the R/W fold window.
pub fn run_pmars_battle_with(
    rounds: u32,
    position: u32,
    warriors: &[&Path],
    limit: Option<u32>,
) -> Tally {
    let mut cmd = Command::new(pmars_path());
    cmd.arg("-b").arg("-r").arg(rounds.to_string());
    cmd.arg("-F").arg(position.to_string());
    if let Some(l) = limit {
        cmd.arg("-R").arg(l.to_string());
        cmd.arg("-W").arg(l.to_string());
    }
    for w in warriors {
        cmd.arg(w);
    }
    let output = cmd.output().expect("pmars invocation failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_pmars_tally(&stdout, warriors.len()).unwrap_or_else(|| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!("could not parse pmars output:\nstdout: {stdout}\nstderr: {stderr}");
    })
}

/// Run pmars with `-f` (checksum-seeded positioning) in brief mode.
pub fn run_pmars_battle_checksum_seed(rounds: u32, warriors: &[&Path]) -> Tally {
    let mut cmd = Command::new(pmars_path());
    cmd.arg("-b").arg("-r").arg(rounds.to_string()).arg("-f");
    for w in warriors {
        cmd.arg(w);
    }
    let output = cmd.output().expect("pmars invocation failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_pmars_tally(&stdout, warriors.len()).unwrap_or_else(|| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!("could not parse pmars output:\nstdout: {stdout}\nstderr: {stderr}");
    })
}

/// dmars counterpart of [`run_pmars_battle_checksum_seed`]: drive the
/// in-process simulator with `seed = rng(checksum_warriors(listings))`
/// rather than an `-F`-derived seed.
pub fn run_dmars_battle_checksum_seed(rounds: u32, warriors: &[&Path]) -> Tally {
    use dmars::asm::assemble;
    use dmars::sim::{Battle, Outcome, PSpaceStore, rng, seed as seed_mod};

    let core_size = 8000u32;
    let max_cycles = 80000u64;
    let max_processes = 8000u32;
    let max_length = 100usize;
    let separation = 100u32;
    let pspace_size = (core_size as usize / 16).max(1);

    let listings: Vec<dmars::asm::listing::ListingOutput> = warriors
        .iter()
        .map(|p| {
            let src = std::fs::read_to_string(p).expect("read warrior");
            assemble(&src).expect("assemble warrior")
        })
        .collect();

    let refs: Vec<&dmars::asm::listing::ListingOutput> = listings.iter().collect();
    let checksum = seed_mod::checksum_warriors(&refs, core_size).expect("checksum warriors");
    let initial_seed = seed_mod::seed_from_checksum(checksum);

    let per_round_positions: Vec<Vec<u32>> = if warriors.len() == 2 {
        rng::positions_for_2warrior_from_seed(initial_seed, rounds, core_size, separation)
            .into_iter()
            .map(|p| vec![0, p])
            .collect()
    } else {
        let mut seed = initial_seed;
        let mut v = Vec::with_capacity(rounds as usize);
        for _ in 0..rounds {
            let (pos, new_seed) =
                rng::positions_for_nwarrior_battle(seed, warriors.len(), core_size, separation);
            v.push(pos);
            seed = new_seed;
        }
        v
    };

    let mut wins = vec![0u32; warriors.len()];
    let mut ties = 0u32;
    let mut pspaces = PSpaceStore::new(pspace_size, core_size);
    for (round_idx, round_positions) in per_round_positions.iter().enumerate() {
        let mut battle = Battle::with_pspaces(
            core_size as usize,
            max_cycles,
            max_processes,
            std::mem::take(&mut pspaces),
        );
        for (listing, pos) in listings.iter().zip(round_positions.iter()) {
            battle
                .load(None, listing, *pos, max_length)
                .expect("load warrior");
        }
        let starter = round_idx % warriors.len();
        match battle.run_from(starter).outcome {
            Outcome::Winner(w) => wins[w] += 1,
            Outcome::Tie | Outcome::AllDead => ties += 1,
            Outcome::NoWarriors => unreachable!(),
        }
        pspaces = battle.into_pspaces();
    }
    Tally { wins, ties }
}

fn parse_pmars_tally(stdout: &str, n_warriors: usize) -> Option<Tally> {
    // 2-warrior output: single `Results: W1 W2 ties` line (str_eng.c's
    // `resultsWLT` = "Results: %d %d %d\n").
    if n_warriors == 2 {
        for line in stdout.lines() {
            if let Some(rest) = line.strip_prefix("Results:") {
                let parts: Vec<u32> = rest
                    .split_whitespace()
                    .filter_map(|p| p.parse().ok())
                    .collect();
                if parts.len() == 3 {
                    return Some(Tally {
                        wins: parts[..2].to_vec(),
                        ties: parts[2],
                    });
                }
            }
        }
        return None;
    }

    // 3+ warrior output (cdb.c:2510): one indented `  Results: s0 s1
    // ... s(n-1) deaths` line per warrior. `s0` = rounds survived
    // alone (a win); `s1..s(n-1)` = rounds survived as one of 2, 3,
    // ... co-survivors (i.e. ties).
    let mut wins = vec![0u32; n_warriors];
    let mut ties_by_group_size = vec![0u32; n_warriors]; // index j = (j+1)-way tie rows
    let mut rows_seen = 0usize;
    for line in stdout.lines() {
        let stripped = line.trim_start();
        let Some(rest) = stripped.strip_prefix("Results:") else {
            continue;
        };
        let parts: Vec<u32> = rest
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect();
        // Each row has n_warriors score entries + 1 deaths entry.
        if parts.len() != n_warriors + 1 {
            continue;
        }
        if rows_seen < n_warriors {
            wins[rows_seen] = parts[0];
            for j in 1..n_warriors {
                ties_by_group_size[j] = ties_by_group_size[j].saturating_add(parts[j]);
            }
        }
        rows_seen += 1;
    }
    if rows_seen < n_warriors {
        return None;
    }
    // Each k-way tied round is counted k times across warriors, so divide.
    let mut ties = 0u32;
    for (j, count) in ties_by_group_size.iter().enumerate().skip(1) {
        let group_size = (j + 1) as u32;
        ties += count / group_size;
    }
    Some(Tally { wins, ties })
}

/// Run dmars's in-process simulator with the same configuration and
/// return the tally. Mirrors `pmars -F <position> -r <rounds>` exactly:
/// in a 2-warrior battle the `position` value seeds pmars's per-round
/// rng, so warrior 1's position changes each round.
pub fn run_dmars_battle(rounds: u32, position: u32, warriors: &[&Path]) -> Tally {
    run_dmars_battle_with(rounds, position, warriors, None)
}

pub fn run_dmars_battle_with(
    rounds: u32,
    position: u32,
    warriors: &[&Path],
    limit: Option<u32>,
) -> Tally {
    use dmars::asm::assemble;
    use dmars::sim::{Battle, Outcome, PSpaceStore, rng};

    let core_size = 8000u32;
    let max_cycles = 80000u64;
    let max_processes = 8000u32;
    let max_length = 100usize;
    let separation = 100u32;
    let pspace_size = (core_size as usize / 16).max(1);

    let listings: Vec<dmars::asm::listing::ListingOutput> = warriors
        .iter()
        .map(|p| {
            let src = std::fs::read_to_string(p).expect("read warrior");
            assemble(&src).expect("assemble warrior")
        })
        .collect();

    // pmars's per-round positions. 2-warrior: drive the 2-warrior LCG.
    // 3+ warriors: drive posit()/npos() with seed = F - separation.
    let per_round_positions: Vec<Vec<u32>> = if warriors.len() == 2 {
        rng::positions_for_2warrior_battle(position as i32, rounds, core_size, separation)
            .into_iter()
            .map(|p| vec![0, p])
            .collect()
    } else {
        let mut seed = (position as i32).wrapping_sub(separation as i32);
        let mut v = Vec::with_capacity(rounds as usize);
        for _ in 0..rounds {
            let (pos, new_seed) =
                rng::positions_for_nwarrior_battle(seed, warriors.len(), core_size, separation);
            v.push(pos);
            seed = new_seed;
        }
        v
    };

    let mut wins = vec![0u32; warriors.len()];
    let mut ties = 0u32;
    let mut pspaces = PSpaceStore::new(pspace_size, core_size);
    for (round_idx, round_positions) in per_round_positions.iter().enumerate() {
        let mut battle = Battle::with_pspaces(
            core_size as usize,
            max_cycles,
            max_processes,
            std::mem::take(&mut pspaces),
        );
        if let Some(l) = limit {
            battle.set_limit(l);
        }
        for (listing, pos) in listings.iter().zip(round_positions.iter()) {
            battle
                .load(None, listing, *pos, max_length)
                .expect("load warrior");
        }
        // pmars rotates the starting warrior each round.
        let starter = round_idx % warriors.len();
        match battle.run_from(starter).outcome {
            Outcome::Winner(w) => wins[w] += 1,
            Outcome::Tie | Outcome::AllDead => ties += 1,
            Outcome::NoWarriors => unreachable!(),
        }
        pspaces = battle.into_pspaces();
    }
    Tally { wins, ties }
}

/// Run pmars in assembly-only mode against `warrior_path` and return the
/// combined stdout+stderr.
pub fn run_pmars_listing(warrior_path: &Path) -> String {
    let output = Command::new(pmars_path())
        .arg("-A")
        .arg("-r")
        .arg("2")
        .arg(warrior_path)
        .output()
        .expect("pmars invocation failed");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    combined
}

/// Run pmars in ICWS'88 assembly-only mode (`-A -8`) and return the
/// combined stdout+stderr.
pub fn run_pmars_listing_icws88(warrior_path: &Path) -> String {
    let output = Command::new(pmars_path())
        .arg("-A")
        .arg("-8")
        .arg(warrior_path)
        .output()
        .expect("pmars invocation failed");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    combined
}

/// Exit status + combined output from `pmars -A -8 <warrior>`. Used to
/// verify that warriors which violate '88 rules are rejected on both
/// sides.
pub fn run_pmars_listing_icws88_status(warrior_path: &Path) -> (bool, String) {
    let output = Command::new(pmars_path())
        .arg("-A")
        .arg("-8")
        .arg(warrior_path)
        .output()
        .expect("pmars invocation failed");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

pub use dmars::asm::listing::{Instruction, ListingOutput, OrgTarget};

pub use dmars::oracle::parse_listing;
