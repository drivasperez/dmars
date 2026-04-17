//! Simulator-driving state machine for the visualiser.
//!
//! Owns a `Battle`, a `Recording`, and a `Mode` (paused/playing). All
//! UI interaction flows through here: the ratatui layer calls
//! [`Player::tick`] once per frame, plus command methods
//! ([`Player::play`], [`Player::step`], [`Player::seek`], …) on
//! keypresses.
//!
//! The module is deliberately terminal-free so every state transition
//! is exercisable in plain tests. A `proptest` at the bottom runs
//! random `{step, seek}` sequences and checks that the resulting
//! `Battle` is equal to stepping from scratch to the same tick —
//! that's the seek-correctness invariant the Recording/replay dance
//! has to maintain.
//!
//! Scheduling model: one player "tick" = one warrior step_one, taken
//! round-robin starting from `starter`. This matches pmars's
//! `cycles2 = cycles × warriors` slot model and is the finest
//! granularity a user would want to scrub through. Round-end
//! detection mirrors `Battle::run_from` for 1-2 warrior battles —
//! when only one (or zero) warrior remains alive the battle is
//! considered finished and further `step_forward` calls are no-ops.
//! 3+ warrior "budget redistribution" (pmars sim.c:1280) isn't
//! modelled here; the visualiser just keeps round-robin'ing the
//! survivors until `max_ticks` is reached.

use std::time::Duration;

use crate::sim::Battle;

use super::recording::{Recording, Snapshot};

/// A compact record of one warrior's step: who ran, at what tick,
/// and which core addresses changed as a result. The App drains these
/// every frame to attribute ownership/recency to the correct writer.
/// Intentionally excludes the actual cell values (the renderer only
/// cares about *which* cells moved, not what into).
#[derive(Debug, Clone)]
pub struct StepEvent {
    pub tick: u64,
    pub wid: u8,
    pub writes: Vec<u32>,
}

/// Simulator + history + play-state. See module docs.
#[derive(Debug)]
pub struct Player {
    /// Canonical "round start" state. A `Restart` seeks back here and
    /// drops every recorded snapshot; without it the earliest
    /// reachable tick would only be `recording.earliest_tick()`.
    initial: Battle,
    /// Active battle at `current_tick`.
    battle: Battle,
    recording: Recording,
    mode: Mode,
    current_tick: u64,
    /// Cycle budget. A `step_forward` past this point stops.
    max_ticks: u64,
    /// Ticks between snapshots. Tick 0 is always captured.
    snapshot_interval: u64,
    /// Round-robin scheduler state: next wid index to try. Wraps mod
    /// `warriors.len()`.
    next_wid: usize,
    /// Round-robin starter offset. Fixed for the life of the Player;
    /// callers supply this via `starter` in [`Player::new`].
    starter: usize,
    /// `true` once the round has resolved (<=1 warriors alive in an
    /// n≥2 battle, or the sole warrior died in an n=1 battle).
    /// `step_forward` is a no-op while set.
    finished: bool,
    /// The warrior that executed in the most recent `step_one`.
    /// `None` before the first step and after a seek-back that lands
    /// at tick 0.
    last_step_wid: Option<u8>,
    /// Pending step events, drained by the renderer each frame.
    /// Populated by `step_one`; cleared by `seek`/`restart` because
    /// those invalidate attribution for the old timeline.
    pending_events: Vec<StepEvent>,
}

/// Player mode. `Playing` carries the desired rate in cycles per
/// second plus a fractional-cycle accumulator so slow rates (e.g. 2
/// cps) don't round down to zero per frame at 60 Hz.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Paused,
    Playing { rate_cps: f64, accum: f64 },
}

impl Mode {
    pub fn is_playing(self) -> bool {
        matches!(self, Mode::Playing { .. })
    }

    pub fn rate(self) -> Option<f64> {
        match self {
            Mode::Paused => None,
            Mode::Playing { rate_cps, .. } => Some(rate_cps),
        }
    }
}

impl Player {
    /// Build a Player from a ready-to-run `Battle`. `max_ticks` is
    /// the hard cap (typically `max_cycles × warriors`);
    /// `snapshot_interval` determines how fine-grained rewind is at
    /// the cost of memory (`ring_capacity × interval` is the deepest
    /// reachable rewind). `ring_capacity` is the Recording's ring
    /// size.
    ///
    /// An initial snapshot at tick 0 is recorded so
    /// `earliest_reachable_tick()` == 0 from the start.
    pub fn new(
        battle: Battle,
        starter: usize,
        max_ticks: u64,
        snapshot_interval: u64,
        ring_capacity: usize,
    ) -> Self {
        assert!(snapshot_interval > 0, "snapshot_interval must be > 0");
        assert!(ring_capacity >= 1, "ring_capacity must be >= 1");
        let initial = battle.clone();
        let mut recording = Recording::new(ring_capacity);
        recording.push(Snapshot { tick: 0, battle: battle.clone() });
        let finished = Self::battle_finished(&battle);
        Self {
            initial,
            battle,
            recording,
            mode: Mode::Paused,
            current_tick: 0,
            max_ticks,
            snapshot_interval,
            next_wid: 0,
            starter,
            finished,
            last_step_wid: None,
            pending_events: Vec::new(),
        }
    }

    pub fn last_step_wid(&self) -> Option<u8> {
        self.last_step_wid
    }

    /// Ticks of every retained snapshot in `recording`. For the
    /// scrubber widget's faint tick overlay.
    pub fn snapshot_ticks(&self) -> impl Iterator<Item = u64> + '_ {
        self.recording.ticks()
    }

    /// Consume all buffered [`StepEvent`]s since the last drain.
    /// Ordered by tick. The App calls this each frame to update its
    /// per-cell owner/recency maps with correct attribution.
    pub fn drain_step_events(&mut self) -> Vec<StepEvent> {
        std::mem::take(&mut self.pending_events)
    }

    pub fn battle(&self) -> &Battle {
        &self.battle
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn current_tick(&self) -> u64 {
        self.current_tick
    }

    pub fn max_ticks(&self) -> u64 {
        self.max_ticks
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn snapshot_interval(&self) -> u64 {
        self.snapshot_interval
    }

    /// The deepest reachable backward-seek: `initial` always anchors
    /// tick 0, so this is 0 unless the caller has pruned the initial
    /// via some mechanism we haven't added yet. The field exists so
    /// the scrubber widget can shade the unreachable prefix if that
    /// ever changes.
    pub fn earliest_reachable_tick(&self) -> u64 {
        // `initial` is always available → we can always seek to 0.
        0
    }

    pub fn pause(&mut self) {
        self.mode = Mode::Paused;
    }

    /// Start playing at `rate_cps` cycles per second. Resets the
    /// fractional accumulator so rate changes don't leak residual
    /// cycles across resumes.
    pub fn play(&mut self, rate_cps: f64) {
        assert!(rate_cps > 0.0, "rate_cps must be positive");
        self.mode = Mode::Playing { rate_cps, accum: 0.0 };
    }

    pub fn toggle_play(&mut self, default_rate_cps: f64) {
        match self.mode {
            Mode::Paused => self.play(default_rate_cps),
            Mode::Playing { .. } => self.pause(),
        }
    }

    /// Change the play rate. If currently paused, does nothing — the
    /// caller pairs this with `play()` if they want to also start.
    pub fn set_rate(&mut self, rate_cps: f64) {
        if let Mode::Playing { accum, .. } = self.mode {
            self.mode = Mode::Playing { rate_cps, accum };
        }
    }

    /// Discrete N-step advance. Respects `max_ticks` and `finished`.
    /// Returns the number of ticks actually advanced (may be < n).
    pub fn step_forward(&mut self, n: u64) -> u64 {
        let mut advanced = 0;
        for _ in 0..n {
            if self.finished || self.current_tick >= self.max_ticks {
                break;
            }
            self.step_one();
            advanced += 1;
            if self.current_tick % self.snapshot_interval == 0
                && self
                    .recording
                    .latest_tick()
                    .map(|t| t < self.current_tick)
                    .unwrap_or(true)
            {
                self.recording.push(Snapshot {
                    tick: self.current_tick,
                    battle: self.battle.clone(),
                });
            }
        }
        advanced
    }

    /// Rewind by up to `n` ticks via `seek(current - n)` (clamped to
    /// 0). Returns the new `current_tick`.
    pub fn step_backward(&mut self, n: u64) -> u64 {
        let target = self.current_tick.saturating_sub(n);
        self.seek(target);
        self.current_tick
    }

    /// Seek to absolute `target` tick, clamping to `[0, max_ticks]`.
    /// Forward seeks use `step_forward`; backward seeks restore the
    /// nearest snapshot ≤ target, truncate the ring's future
    /// snapshots, then step forward to target. The `initial` field
    /// is the fallback when the ring has been evicted past target.
    pub fn seek(&mut self, target: u64) {
        let target = target.min(self.max_ticks);

        if target == self.current_tick {
            return;
        }

        if target > self.current_tick {
            let delta = target - self.current_tick;
            let _ = self.step_forward(delta);
            return;
        }

        // Backward seek: restore the nearest snapshot ≤ target. If
        // the ring has evicted that far back we fall through to the
        // `initial` baseline — always available because we held
        // onto it in `new`.
        let (restore_from, restore_tick) = match self.recording.nearest_at_or_before(target) {
            Some(snap) => (snap.battle.clone(), snap.tick),
            None => (self.initial.clone(), 0u64),
        };
        self.battle = restore_from;
        self.current_tick = restore_tick;
        // Reset scheduler state: the snapshot was taken at the end
        // of some tick, so the next warrior to run is whichever
        // `starter` would pick at the top of a round. We re-seed
        // `next_wid` to 0 so the resumed round-robin matches what
        // the original forward run would have done at that tick.
        self.next_wid = 0;
        self.last_step_wid = None;
        self.pending_events.clear();
        self.finished = Self::battle_finished(&self.battle);
        // Drop any snapshot strictly after target — they belong to
        // the old future timeline.
        self.recording.truncate_after(target);
        // Step forward to target.
        let delta = target - self.current_tick;
        let _ = self.step_forward(delta);
    }

    /// Restart: reset to `initial`, tick 0, drop all recorded
    /// history beyond the tick-0 snapshot, pause.
    pub fn restart(&mut self) {
        self.battle = self.initial.clone();
        self.current_tick = 0;
        self.next_wid = 0;
        self.finished = Self::battle_finished(&self.battle);
        self.mode = Mode::Paused;
        self.last_step_wid = None;
        self.pending_events.clear();
        // Rebuild recording from scratch.
        self.recording = Recording::new(self.recording.capacity());
        self.recording.push(Snapshot { tick: 0, battle: self.battle.clone() });
    }

    /// Advance the simulator by whatever fraction of a cycle the
    /// real-time delta `dt` at the current rate earns. Paused is a
    /// no-op. Returns the integer ticks consumed this call.
    pub fn tick(&mut self, dt: Duration) -> u64 {
        let Mode::Playing { rate_cps, mut accum } = self.mode else {
            return 0;
        };
        accum += dt.as_secs_f64() * rate_cps;
        let whole = accum.trunc() as u64;
        accum -= whole as f64;
        self.mode = Mode::Playing { rate_cps, accum };
        if whole == 0 {
            return 0;
        }
        let advanced = self.step_forward(whole);
        if advanced < whole {
            // Hit a terminal state — reset accum so we don't keep
            // accumulating fractional cycles forever.
            if let Mode::Playing { rate_cps, .. } = self.mode {
                self.mode = Mode::Playing { rate_cps, accum: 0.0 };
            }
        }
        advanced
    }

    /// Step the next round-robin warrior. Caller guarantees
    /// `!self.finished` and budget remaining.
    fn step_one(&mut self) {
        let n = self.battle.warriors().len();
        debug_assert!(n > 0);
        // Walk the ring starting from (starter + next_wid) until we
        // find a live warrior. A fully-dead ring means `finished`
        // should already be true — guard just in case.
        for _ in 0..n {
            let wid = (self.starter + self.next_wid) % n;
            self.next_wid = (self.next_wid + 1) % n;
            if self.battle.warriors()[wid].is_alive() {
                // Clear the core's write log so the post-step read
                // captures exactly this instruction's writes.
                // Crucially this catches same-value writes (two
                // imps stomping identical MOV.I on each other)
                // which a diff-based observer would miss.
                self.battle.core_mut().clear_write_log();
                let _ = self.battle.step_one(wid);
                self.current_tick += 1;
                self.last_step_wid = Some(wid as u8);

                let writes: Vec<u32> = self.battle.core().write_log().to_vec();
                if !writes.is_empty() {
                    self.pending_events.push(StepEvent {
                        tick: self.current_tick,
                        wid: wid as u8,
                        writes,
                    });
                }

                if Self::battle_finished(&self.battle) {
                    self.finished = true;
                }
                return;
            }
        }
        // All warriors dead before we could step — mark finished.
        self.finished = true;
    }

    /// Battle-finished predicate mirroring `Battle::run_from`'s
    /// 2-warrior end: for n=1, finished iff the sole warrior died.
    /// For n≥2, finished iff fewer than 2 are alive.
    fn battle_finished(battle: &Battle) -> bool {
        let alive = battle.alive_count();
        let n = battle.warriors().len();
        if n == 0 {
            return true;
        }
        if n == 1 { alive == 0 } else { alive <= 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    fn imp_vs_dwarf() -> Battle {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let dwarf = assemble(
            "ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n",
        )
        .unwrap();
        let mut b = Battle::new(8000, 10_000, 64);
        b.load(Some("imp".into()), &imp, 0, 100).unwrap();
        b.load(Some("dwarf".into()), &dwarf, 200, 100).unwrap();
        b
    }

    fn lone_imp() -> Battle {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(None, &imp, 0, 100).unwrap();
        b
    }

    #[test]
    fn new_starts_paused_at_tick_zero() {
        let p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        assert_eq!(p.current_tick(), 0);
        assert_eq!(p.mode(), Mode::Paused);
        assert!(!p.is_finished());
    }

    #[test]
    fn step_forward_advances_tick() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        assert_eq!(p.step_forward(5), 5);
        assert_eq!(p.current_tick(), 5);
    }

    #[test]
    fn step_forward_respects_max_ticks() {
        let mut p = Player::new(lone_imp(), 0, 3, 256, 16);
        assert_eq!(p.step_forward(10), 3);
        assert_eq!(p.current_tick(), 3);
    }

    #[test]
    fn seek_forward_equals_step_forward() {
        let mut a = Player::new(lone_imp(), 0, 10_000, 256, 16);
        let mut b = Player::new(lone_imp(), 0, 10_000, 256, 16);
        a.step_forward(500);
        b.seek(500);
        assert_eq!(a.current_tick(), b.current_tick());
        assert_eq!(a.battle(), b.battle());
    }

    #[test]
    fn seek_backward_restores_prior_state() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 64, 16);
        let mut snapshot = Player::new(lone_imp(), 0, 10_000, 64, 16);
        snapshot.step_forward(100);
        let expected = snapshot.battle().clone();

        p.step_forward(500);
        p.seek(100);
        assert_eq!(p.current_tick(), 100);
        assert_eq!(p.battle(), &expected);
    }

    #[test]
    fn seek_past_evicted_snapshots_falls_back_to_initial() {
        // Tiny ring: just enough to force eviction past tick 0.
        // snapshot_interval=10, ring=3 → snapshots at the 3 most
        // recent multiples-of-10. Seeking to tick 5 after 500 steps
        // requires the initial fallback.
        let mut p = Player::new(lone_imp(), 0, 10_000, 10, 3);
        p.step_forward(500);
        // Ring now holds snapshots at {480, 490, 500}; seeking to 5
        // means restoring initial (tick 0) and stepping 5 times.
        p.seek(5);
        let mut fresh = Player::new(lone_imp(), 0, 10_000, 10, 3);
        fresh.step_forward(5);
        assert_eq!(p.current_tick(), 5);
        assert_eq!(p.battle(), fresh.battle());
    }

    #[test]
    fn restart_returns_to_initial_and_pauses() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        p.play(100.0);
        p.step_forward(42);
        p.restart();
        assert_eq!(p.current_tick(), 0);
        assert_eq!(p.mode(), Mode::Paused);
    }

    #[test]
    fn tick_advances_in_whole_cycles_only() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        p.play(2.0); // 2 cycles/sec
        // 100 ms → 0.2 cycles → accum 0.2, no advance yet.
        assert_eq!(p.tick(Duration::from_millis(100)), 0);
        assert_eq!(p.current_tick(), 0);
        // Another 500 ms → 1.0 more cycle. Total accum 1.2 →
        // advance 1, keep 0.2.
        assert_eq!(p.tick(Duration::from_millis(500)), 1);
        assert_eq!(p.current_tick(), 1);
    }

    #[test]
    fn tick_is_noop_when_paused() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        assert_eq!(p.tick(Duration::from_secs(1)), 0);
        assert_eq!(p.current_tick(), 0);
    }

    #[test]
    fn finished_flag_blocks_further_advance() {
        // DAT kills its only process immediately in a 1-warrior
        // battle → finished = true after the first step.
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(None, &dat, 0, 100).unwrap();
        let mut p = Player::new(b, 0, 10_000, 256, 16);
        assert_eq!(p.step_forward(1), 1);
        assert!(p.is_finished());
        assert_eq!(p.step_forward(100), 0);
        assert_eq!(p.current_tick(), 1);
    }

    #[test]
    fn toggle_play_flips_between_modes() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 256, 16);
        p.toggle_play(100.0);
        assert!(p.mode().is_playing());
        p.toggle_play(100.0);
        assert!(!p.mode().is_playing());
    }

    #[test]
    fn snapshots_recorded_at_interval() {
        let mut p = Player::new(lone_imp(), 0, 10_000, 50, 16);
        p.step_forward(175);
        // Expected snapshot ticks: 0 (initial), 50, 100, 150.
        let ticks: Vec<u64> = p.recording.ticks().collect();
        assert_eq!(ticks, vec![0, 50, 100, 150]);
    }

    #[test]
    fn round_ends_when_one_warrior_alive() {
        // imp + DAT: imp immediately has the field to itself.
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let dat = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut b = Battle::new(8000, 10_000, 64);
        b.load(Some("imp".into()), &imp, 0, 100).unwrap();
        b.load(Some("dat".into()), &dat, 200, 100).unwrap();
        let mut p = Player::new(b, 0, 10_000, 256, 16);
        // Advance until finished.
        p.step_forward(10);
        assert!(p.is_finished());
    }

    /// Regression for the two-imps-crossing bug: when warrior 1
    /// writes the identical MOV.I into a cell warrior 0 already
    /// owns (or vice versa), the `StepEvent` must still be emitted
    /// with warrior 1 as the writer. Without this, ownership
    /// attribution "sticks" on whichever warrior reached the cell
    /// first — the exact symptom the user reported.
    #[test]
    fn two_imps_crossing_emit_events_for_same_value_writes() {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(Some("imp1".into()), &imp, 0, 100).unwrap();
        // Place imp2 only 10 cells ahead so imp1 overruns imp2's
        // trail quickly. imp2 runs first in each cycle (wid=1 after
        // wid=0 in round-robin), so by the time imp1 has moved
        // 20 cells it's writing into cells imp2 already covered.
        b.load(Some("imp2".into()), &imp, 10, 100).unwrap();
        let mut p = Player::new(b, 0, 10_000, 128, 32);
        p.step_forward(100);
        let events = p.drain_step_events();
        assert!(!events.is_empty());

        // At least one event from each warrior.
        let wid0_events = events.iter().filter(|e| e.wid == 0).count();
        let wid1_events = events.iter().filter(|e| e.wid == 1).count();
        assert!(wid0_events > 0, "no events for warrior 0");
        assert!(wid1_events > 0, "no events for warrior 1");

        // And at least one address appears in events from *both*
        // warriors — proof that the second writer's event was
        // emitted even though the cell already held an identical
        // MOV.I from the first.
        use std::collections::HashSet;
        let mut wid0_addrs: HashSet<u32> = HashSet::new();
        let mut wid1_addrs: HashSet<u32> = HashSet::new();
        for e in &events {
            let set = if e.wid == 0 { &mut wid0_addrs } else { &mut wid1_addrs };
            set.extend(e.writes.iter().copied());
        }
        let shared = wid0_addrs.intersection(&wid1_addrs).count();
        assert!(
            shared > 0,
            "no addresses written by both warriors — same-value \
             writes are being silently dropped. wid0={wid0_addrs:?} wid1={wid1_addrs:?}"
        );
    }

    #[test]
    fn imp_vs_dwarf_seek_round_trip() {
        // Full-featured battle: non-trivial state, many writes.
        let mut p = Player::new(imp_vs_dwarf(), 0, 10_000, 128, 32);
        p.step_forward(400);
        let at_400 = p.battle().clone();
        p.step_forward(200);
        p.seek(400);
        assert_eq!(p.current_tick(), 400);
        assert_eq!(p.battle(), &at_400);
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;
    use crate::asm::assemble;
    use proptest::prelude::*;

    /// Operations a random test can perform on a Player. Play/pause
    /// are omitted because they don't change simulator state on
    /// their own — only `step_forward` and `seek` move the timeline,
    /// so those are what we mix.
    #[derive(Debug, Clone)]
    enum Op {
        StepForward(u64),
        Seek(u64),
    }

    fn op_strategy(max_seek: u64) -> impl Strategy<Value = Op> {
        prop_oneof![
            (1u64..50).prop_map(Op::StepForward),
            (0u64..max_seek).prop_map(Op::Seek),
        ]
    }

    fn two_warrior_battle() -> Battle {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let dwarf = assemble(
            "ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n",
        )
        .unwrap();
        let mut b = Battle::new(8000, 10_000, 64);
        b.load(Some("imp".into()), &imp, 0, 100).unwrap();
        b.load(Some("dwarf".into()), &dwarf, 200, 100).unwrap();
        b
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

        /// The central seek-correctness property: for any mix of
        /// step_forward and seek operations, the resulting Battle is
        /// indistinguishable from stepping a fresh Player from 0 to
        /// the final `current_tick`.
        #[test]
        fn mixed_ops_match_forward_replay(
            ops in proptest::collection::vec(op_strategy(400), 1..40),
        ) {
            let mut p = Player::new(two_warrior_battle(), 0, 10_000, 32, 8);
            for op in &ops {
                match op {
                    Op::StepForward(n) => { p.step_forward(*n); }
                    Op::Seek(t) => { p.seek(*t); }
                }
                if p.is_finished() {
                    break;
                }
            }
            let final_tick = p.current_tick();
            let final_battle = p.battle().clone();

            let mut fresh = Player::new(two_warrior_battle(), 0, 10_000, 32, 8);
            fresh.step_forward(final_tick);
            prop_assert_eq!(fresh.current_tick(), final_tick);
            prop_assert_eq!(fresh.battle(), &final_battle);
        }
    }
}
