//! Round-execution loop. Owns a `Core` and a set of `Warrior`s and runs
//! them under round-robin scheduling until either one warrior survives or
//! the cycle budget is exhausted.
//!
//! Scheduling matches pmars's intent: each round-robin pass gives every
//! living warrior exactly one process-execution. A round ends when fewer
//! than two warriors remain alive (one wins) or when `max_cycles` passes
//! have completed (tie among survivors).
//!
//! Multi-warrior semantics mirror pmars sim.c:
//!   * cycle budget is `max_cycles * n_warriors` slots (one slot = one
//!     process execution), consumed linearly in `starter, starter+1, …`
//!     order with dead warriors skipped;
//!   * when a warrior dies with ≥ 2 still alive (only possible for 3+
//!     warriors — 2-warrior battles end the instant anyone dies), the
//!     remaining budget is shaved: `cycle = cycle - 1 - (cycle - 1) /
//!     warriorsLeft_before_decrement` (sim.c:1280). This redistributes
//!     the dead warrior's future slots to the survivors.

use std::path::PathBuf;

use crate::asm::listing::ListingOutput;
use crate::sim::core::{Core, LoadError};
use crate::sim::exec::{StepOutcome, step};
use crate::sim::pspace::PSpaceStore;
use crate::sim::warrior::Warrior;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battle {
    core: Core,
    warriors: Vec<Warrior>,
    /// P-space storage shared across warriors by PIN. Caller may
    /// thread the store between rounds via `into_pspaces` /
    /// `Battle::with_pspaces`.
    pspaces: PSpaceStore,
    max_cycles: u64,
    max_processes: u32,
    /// R/W address-fold window (pmars `-R`/`-W`). Defaults to
    /// `core_size` (no restriction). See `exec::fold`.
    limit: u32,
}

impl Battle {
    pub fn new(core_size: usize, max_cycles: u64, max_processes: u32) -> Self {
        Self::with_pspaces(
            core_size,
            max_cycles,
            max_processes,
            PSpaceStore::new((core_size / 16).max(1), core_size as u32),
        )
    }

    /// Build a battle using the supplied `PSpaceStore`. Use this to
    /// thread P-space state (including `last_result` per warrior) across
    /// the rounds of a multi-round tournament. The store's warrior
    /// assignment is preserved, so warriors must be re-loaded in the
    /// same order as the prior round.
    pub fn with_pspaces(
        core_size: usize,
        max_cycles: u64,
        max_processes: u32,
        pspaces: PSpaceStore,
    ) -> Self {
        Self {
            core: Core::new(core_size),
            warriors: Vec::new(),
            pspaces,
            max_cycles,
            max_processes,
            limit: core_size as u32,
        }
    }

    /// Override the R/W limit (pmars `-R`/`-W`). Must be in `(0,
    /// core_size]`; defaults to `core_size`. We only support the
    /// symmetric case — pmars lets `-R` and `-W` differ but the extra
    /// machinery to track read- and write-folded addresses per
    /// operand isn't worth it until we see a warrior that needs it.
    pub fn set_limit(&mut self, limit: u32) {
        let cs = self.core.size() as u32;
        assert!(limit > 0 && limit <= cs, "limit must be in (0, core_size]");
        self.limit = limit;
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Mutable access to the core. Intended for bookkeeping that
    /// sits beside execution — e.g. the TUI clears the core's
    /// write log between steps via `core_mut().clear_write_log()`.
    /// Headless `run` paths don't need this.
    pub fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    pub fn warriors(&self) -> &[Warrior] {
        &self.warriors
    }

    pub fn pspaces(&self) -> &PSpaceStore {
        &self.pspaces
    }

    /// Recover the (now-updated) P-space store — feed it into the next
    /// round via [`Battle::with_pspaces`].
    pub fn into_pspaces(self) -> PSpaceStore {
        self.pspaces
    }

    /// Load a warrior at `position`, picking up its `pin` value from the
    /// listing. Returns the assigned warrior id.
    pub fn load(
        &mut self,
        name: Option<String>,
        listing: &ListingOutput,
        position: u32,
        max_length: usize,
    ) -> Result<usize, LoadError> {
        let id = self.warriors.len();
        let loaded = self.core.load(listing, position, max_length)?;
        // Resolve the pspace slot so we can cache it on the Warrior.
        // When we're resuming a store from a prior round the slot is
        // already recorded; otherwise allocate a new one via PIN
        // matching.
        // First time we see this warrior id: let the store allocate a
        // slot (honouring PIN) and seed `last_result` to pmars's
        // core_size-1 sentinel. On subsequent rounds (same Battle
        // rebuilt with a resumed store) the slot and the most recent
        // `last_result` are already there — we copy both onto the new
        // warrior so the hot path reads from the warrior directly.
        let slot = if self.pspaces.warrior_count() <= id {
            let (_wid, slot) = self.pspaces.add_warrior(listing.pin);
            slot
        } else {
            self.pspaces.warrior_slot(id)
        };
        let last_result = self.pspaces.last_result(id);
        self.warriors.push(Warrior::new(
            id,
            name,
            loaded,
            self.max_processes,
            slot,
            last_result,
        ));
        Ok(id)
    }

    /// Single warrior, single step. Used by the trace driver. Returns
    /// `(pc, outcome, processes_after)` or `None` if the warrior was dead.
    pub fn step_one(&mut self, wid: usize) -> Option<(u32, StepOutcome, u32)> {
        if !self.warriors[wid].is_alive() {
            return None;
        }
        let pc = self.warriors[wid].pop().unwrap();
        let limit = self.limit;
        let warrior = &mut self.warriors[wid];
        let cells = self.pspaces.cells_mut(warrior.pspace_slot);
        let outcome = step(&mut self.core, warrior, cells, pc, limit);
        Some((pc, outcome, warrior.processes()))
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
    ///
    /// Uses pmars's slot-based budget model (sim.c `cycles2 = cycles *
    /// warriors`): each step consumes one slot; when a warrior dies
    /// with ≥ 2 still alive (only reachable in 3+ warrior battles —
    /// 2-warrior rounds end the instant anyone dies), the remaining
    /// slot budget is reduced via `cycle = cycle - 1 - (cycle - 1) /
    /// warriorsLeft_before_dec`, *plus* one more from the implicit
    /// `--cycle` after `continue`. Hence a "redistributed" death costs
    /// the survivors `2 + (cycle-1)/wl` slots instead of the usual 1.
    ///
    /// Shape-preserving refactor from the original simple double loop:
    /// the 2-warrior fast path (inner `for offset in 0..n`) is
    /// identical to the pre-PSpace-refactor code — no budget math, no
    /// extra branching — so it benches within noise of the older impl.
    /// The slot budget only becomes load-bearing for `n >= 3`.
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
        let mut alive_count = n;
        let redistribute_cycles = n >= 3;
        let mut slots_remaining: u64 = self.max_cycles.saturating_mul(n as u64);
        'outer: for cycle in 0..self.max_cycles {
            for offset in 0..n {
                let wid = (starter_id + offset) % n;
                if !self.warriors[wid].is_alive() {
                    continue;
                }
                let pc = self.warriors[wid].pop().expect("alive warrior has a PC");
                let limit = self.limit;
                let warrior = &mut self.warriors[wid];
                let cells = self.pspaces.cells_mut(warrior.pspace_slot);
                step(&mut self.core, warrior, cells, pc, limit);

                if !self.warriors[wid].is_alive() {
                    alive_count -= 1;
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
                    if redistribute_cycles {
                        // pmars sim.c:1280 — redistribute the dead
                        // warrior's slice of the remaining budget over
                        // the survivors. The extra `-1` accounts for
                        // pmars's implicit `--cycle` after the
                        // `continue` inside the switch.
                        let wl = (alive_count + 1) as u64;
                        let c_minus_1 = slots_remaining.saturating_sub(1);
                        slots_remaining = slots_remaining
                            .saturating_sub(2)
                            .saturating_sub(c_minus_1 / wl);
                    } else {
                        slots_remaining = slots_remaining.saturating_sub(1);
                    }
                } else {
                    slots_remaining = slots_remaining.saturating_sub(1);
                }

                if redistribute_cycles && slots_remaining == 0 {
                    break 'outer;
                }
            }
        }

        let survivors: Vec<usize> = (0..n).filter(|i| self.warriors[*i].is_alive()).collect();
        let outcome = if single_warrior {
            if survivors.is_empty() {
                Outcome::AllDead
            } else {
                Outcome::Winner(0)
            }
        } else if survivors.len() == 1 {
            Outcome::Winner(survivors[0])
        } else {
            Outcome::Tie
        };
        self.finish(outcome, self.max_cycles, survivors)
    }

    /// Round-end bookkeeping: mirror pmars's `nextround:` block —
    /// alive warriors record `lastResult = warriorsLeft`, dead ones get 0.
    /// The updated value is persisted into `self.pspaces` so the
    /// caller reclaims it via `into_pspaces` and threads it into the
    /// next round's `Battle::load`.
    fn finish(&mut self, outcome: Outcome, cycles: u64, survivors: Vec<usize>) -> RoundResult {
        let warriors_left = survivors.len() as u32;
        for (i, w) in self.warriors.iter_mut().enumerate() {
            let v = if w.is_alive() { warriors_left } else { 0 };
            w.last_result = v;
            self.pspaces.set_last_result(i, v);
        }
        RoundResult {
            outcome,
            cycles,
            survivors,
        }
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

    /// Regression: a headless round must not accumulate write-log
    /// entries — logging is opt-in for interactive observers, and an
    /// always-on log grew unbounded over a round (~12% of round time).
    #[test]
    fn headless_run_leaves_write_log_empty() {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 1000, 8);
        battle.load(None, &imp, 0, 100).unwrap();
        let _ = battle.run();
        assert!(battle.core().write_log().is_empty());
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
        // A warrior that just stores the round number into pspace
        // and immediately dies. Then verify last_result reflects the
        // round outcome (=0 since the warrior died alone).
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut store = PSpaceStore::new(500, 8000);
        for _ in 0..3 {
            let mut battle = Battle::with_pspaces(8000, 100, 8, std::mem::take(&mut store));
            battle.load(None, &dat, 0, 100).unwrap();
            let _r = battle.run();
            store = battle.into_pspaces();
            // Single-warrior died → last_result = 0.
            assert_eq!(store.last_result(0), 0);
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

    #[test]
    fn pinned_warriors_share_pspace_cells() {
        // Two warriors with the same pin — STP in one is visible to LDP
        // in the other.
        let stp_writer = assemble(
            "pin 7\n\
             stp.b #99, #3\n\
             dat #0, #0\n\
             END\n",
        )
        .unwrap();
        let ldp_reader = assemble(
            "pin 7\n\
             ldp.b #3, $1\n\
             dat #0, #0\n\
             END\n",
        )
        .unwrap();
        let mut battle = Battle::new(8000, 10, 64);
        battle.load(None, &stp_writer, 0, 100).unwrap();
        battle.load(None, &ldp_reader, 100, 100).unwrap();
        assert!(battle.pspaces().shares_pspace(0, 1));

        // Run one pass: W0 executes STP (writes 99 into shared cell 3),
        // W1 executes LDP which reads that cell 3 into core[101].b.
        let _ = battle.run();
        assert_eq!(battle.core().get(101).b(), 99);
    }

    #[test]
    fn unpinned_warriors_do_not_share_pspace() {
        // No PIN directive — each warrior should get a private slot.
        let writer = assemble("stp.b #77, #4\ndat #0, #0\nEND\n").unwrap();
        let reader = assemble("ldp.b #4, $1\ndat #0, #0\nEND\n").unwrap();
        let mut battle = Battle::new(8000, 10, 64);
        battle.load(None, &writer, 0, 100).unwrap();
        battle.load(None, &reader, 100, 100).unwrap();
        assert!(!battle.pspaces().shares_pspace(0, 1));
        let _ = battle.run();
        // Reader saw 0 from its own uninitialised cell 4, not 77 from the writer.
        assert_eq!(battle.core().get(101).b(), 0);
    }
}
