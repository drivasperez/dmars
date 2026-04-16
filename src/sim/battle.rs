//! Round-execution loop. Owns a `Core` and a set of `Warrior`s and runs
//! them under round-robin scheduling until either one warrior survives or
//! the cycle budget is exhausted.
//!
//! Scheduling matches pmars's intent: each round-robin pass gives every
//! living warrior exactly one process-execution. A round ends when fewer
//! than two warriors remain alive (one wins) or when `max_cycles` passes
//! have completed (tie among survivors).

use std::path::PathBuf;

use crate::asm::listing::ListingOutput;
use crate::sim::core::{Core, LoadError};
use crate::sim::exec::{StepOutcome, step};
use crate::sim::pspace::PSpace;
use crate::sim::warrior::Warrior;

#[derive(Debug)]
pub struct Battle {
    core: Core,
    warriors: Vec<Warrior>,
    /// One PSpace per warrior. Persists across rounds when the caller
    /// reuses it via `into_pspaces` / `Battle::with_pspaces`.
    pspaces: Vec<PSpace>,
    pspace_size: usize,
    max_cycles: u64,
    max_processes: u32,
}

impl Battle {
    pub fn new(core_size: usize, max_cycles: u64, max_processes: u32) -> Self {
        Self::with_pspaces(core_size, max_cycles, max_processes, core_size / 16, Vec::new())
    }

    /// Build a battle that reuses pre-existing PSpaces (one per warrior
    /// you'll subsequently `load`). Use this to thread P-space state
    /// across rounds in a multi-round tournament.
    pub fn with_pspaces(
        core_size: usize,
        max_cycles: u64,
        max_processes: u32,
        pspace_size: usize,
        pspaces: Vec<PSpace>,
    ) -> Self {
        Self {
            core: Core::new(core_size),
            warriors: Vec::new(),
            pspaces,
            pspace_size,
            max_cycles,
            max_processes,
        }
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    pub fn warriors(&self) -> &[Warrior] {
        &self.warriors
    }

    pub fn pspaces(&self) -> &[PSpace] {
        &self.pspaces
    }

    /// Recover the (now-updated) PSpaces — feed them into the next round.
    pub fn into_pspaces(self) -> Vec<PSpace> {
        self.pspaces
    }

    /// Load a warrior at `position`. Returns the assigned warrior id.
    pub fn load(
        &mut self,
        name: Option<String>,
        listing: &ListingOutput,
        position: u32,
        max_length: usize,
    ) -> Result<usize, LoadError> {
        let id = self.warriors.len();
        let loaded = self.core.load(listing, position, max_length)?;
        self.warriors
            .push(Warrior::new(id, name, loaded, self.max_processes));
        if self.pspaces.len() <= id {
            self.pspaces
                .push(PSpace::new(self.pspace_size, self.core.size() as u32));
        }
        Ok(id)
    }

    /// Single warrior, single step. Used by the trace driver. Returns
    /// `(pc, outcome, processes_after)` or `None` if the warrior was dead.
    pub fn step_one(&mut self, wid: usize) -> Option<(u32, StepOutcome, u32)> {
        if !self.warriors[wid].is_alive() {
            return None;
        }
        let pc = self.warriors[wid].pop().unwrap();
        let outcome = step(
            &mut self.core,
            &mut self.warriors[wid],
            &mut self.pspaces[wid],
            pc,
        );
        Some((pc, outcome, self.warriors[wid].processes()))
    }

    /// Number of warriors still alive.
    pub fn alive_count(&self) -> usize {
        self.warriors.iter().filter(|w| w.is_alive()).count()
    }

    /// Run one round to completion. Equivalent to `run_from(0)` — starts
    /// the round-robin at warrior 0.
    pub fn run(&mut self) -> RoundResult {
        self.run_from(0)
    }

    /// Run one round, starting the round-robin at `starter_id`. pmars
    /// rotates this each round (see `starter` in `sim.c`'s
    /// `simulator1()`), so multi-round battles are not equivalent to N
    /// independent runs unless the caller cycles `starter_id` through
    /// `0..warriors`.
    pub fn run_from(&mut self, starter_id: usize) -> RoundResult {
        let n = self.warriors.len();
        if n == 0 {
            return RoundResult {
                outcome: Outcome::NoWarriors,
                cycles: 0,
                survivors: vec![],
            };
        }
        let single_warrior = n == 1;
        // Track live warrior count incrementally to keep the round-end
        // check off the hot path. Initially every loaded warrior is alive.
        let mut alive_count = n;
        for cycle in 0..self.max_cycles {
            for offset in 0..n {
                let wid = (starter_id + offset) % n;
                if !self.warriors[wid].is_alive() {
                    continue;
                }
                let was_alive = true;
                let pc = self.warriors[wid].pop().expect("alive warrior has a PC");
                let _outcome = step(
                    &mut self.core,
                    &mut self.warriors[wid],
                    &mut self.pspaces[wid],
                    pc,
                );
                if was_alive && !self.warriors[wid].is_alive() {
                    alive_count -= 1;
                }
                // pmars ends the round the instant fewer than two
                // warriors are alive — even mid-pass — so the surviving
                // warrior doesn't get a "bonus" execution after the kill
                // shot. Mirror that exactly.
                if single_warrior && alive_count == 0 {
                    return self.finish(Outcome::AllDead, cycle + 1, vec![]);
                }
                if !single_warrior && alive_count <= 1 {
                    let survivor = (0..n).find(|i| self.warriors[*i].is_alive());
                    let (outcome, survivors) = match survivor {
                        Some(w) => (Outcome::Winner(w), vec![w]),
                        None => (Outcome::AllDead, vec![]),
                    };
                    return self.finish(outcome, cycle + 1, survivors);
                }
            }
        }
        // Hit max_cycles: tie among all current survivors.
        let survivors: Vec<usize> = (0..n).filter(|i| self.warriors[*i].is_alive()).collect();
        let outcome = if single_warrior {
            if survivors.is_empty() {
                Outcome::AllDead
            } else {
                Outcome::Winner(0)
            }
        } else {
            Outcome::Tie
        };
        self.finish(outcome, self.max_cycles, survivors)
    }

    /// Round-end bookkeeping: mirror pmars's `nextround:` block —
    /// alive warriors record `lastResult = warriorsLeft`, dead ones get 0.
    fn finish(&mut self, outcome: Outcome, cycles: u64, survivors: Vec<usize>) -> RoundResult {
        let warriors_left = survivors.len() as u32;
        for (i, w) in self.warriors.iter().enumerate() {
            self.pspaces[i].last_result = if w.is_alive() { warriors_left } else { 0 };
        }
        RoundResult { outcome, cycles, survivors }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundResult {
    pub outcome: Outcome,
    pub cycles: u64,
    pub survivors: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Winner(usize),
    Tie,
    AllDead,
    NoWarriors,
}

/// Convenience for the CLI: load a list of (name, listing, position) and
/// run a single round.
pub fn run_round(
    core_size: usize,
    max_cycles: u64,
    max_processes: u32,
    max_length: usize,
    warriors: &[(PathBuf, &ListingOutput, u32)],
) -> Result<(Battle, RoundResult), LoadError> {
    let mut battle = Battle::new(core_size, max_cycles, max_processes);
    for (path, listing, pos) in warriors {
        let name = Some(path.display().to_string());
        battle.load(name, listing, *pos, max_length)?;
    }
    let result = battle.run();
    Ok((battle, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    #[test]
    fn dat_warrior_dies_immediately() {
        let listing = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 1000, 8);
        battle.load(None, &listing, 0, 100).unwrap();
        let r = battle.run();
        assert_eq!(r.outcome, Outcome::AllDead);
        assert_eq!(r.cycles, 1);
    }

    #[test]
    fn imp_survives_max_cycles() {
        let listing = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 100, 8);
        battle.load(None, &listing, 0, 100).unwrap();
        let r = battle.run();
        assert_eq!(r.outcome, Outcome::Winner(0));
        assert_eq!(r.cycles, 100);
    }

    #[test]
    fn imp_vs_dat_imp_wins() {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 1000, 8);
        battle.load(Some("imp".into()), &imp, 0, 100).unwrap();
        battle.load(Some("dat".into()), &dat, 100, 100).unwrap();
        let r = battle.run();
        assert_eq!(r.outcome, Outcome::Winner(0));
        // imp doesn't bomb dat; dat dies on its own first cycle.
        // Round-robin pass 1: imp runs (Continue), then dat runs (Died).
        // After cycle 1: dat dead, only 1 alive → round ends.
        assert_eq!(r.cycles, 1);
    }

    #[test]
    fn pspace_last_result_persists_across_rounds() {
        use crate::sim::PSpace;
        // A warrior that just stores the round number into pspace
        // and immediately dies. Then verify last_result reflects the
        // round outcome (=0 since the warrior died alone).
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut pspaces: Vec<PSpace> = Vec::new();
        for _ in 0..3 {
            let mut battle = Battle::with_pspaces(8000, 100, 8, 500, std::mem::take(&mut pspaces));
            battle.load(None, &dat, 0, 100).unwrap();
            let _r = battle.run();
            pspaces = battle.into_pspaces();
            // Single-warrior died → last_result = 0.
            assert_eq!(pspaces[0].last_result, 0);
        }
    }

    #[test]
    fn first_dat_loses_round_immediately() {
        // Round-robin executes W1 first; it dies; with only one warrior
        // alive (W2, which hasn't run yet), pmars ends the round
        // immediately. W2 wins by default — even though it's also a DAT.
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 1000, 8);
        battle.load(Some("a".into()), &dat, 0, 100).unwrap();
        battle.load(Some("b".into()), &dat, 100, 100).unwrap();
        let r = battle.run();
        assert_eq!(r.outcome, Outcome::Winner(1));
        assert_eq!(r.cycles, 1);
    }
}
