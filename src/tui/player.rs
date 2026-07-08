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

/// Sentinel in `Player::last_touched` meaning "this cell has not
/// been written during the current timeline". The TUI renderer maps
/// it to `Age::Dead` — see `app::NEVER_TOUCHED`.
pub const NEVER_TOUCHED: u64 = u64::MAX;

/// Notable moments the event ticker surfaces. Intentionally coarse
/// (a process spawning a single child = Split, regardless of how;
/// a warrior dying = Death regardless of how) so the ticker reads
/// as "what just happened" rather than a full disassembler trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// A warrior's pool dropped to 0 — it's out.
    Death,
    /// A warrior's pool grew by one (a SPL that fit).
    Split,
    /// The round ended (only one — or zero — survivors).
    RoundEnd,
    /// A PC breakpoint at this address fired.
    PcBreak(u32),
    /// A write breakpoint at this address fired.
    WriteBreak(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub tick: u64,
    pub wid: Option<u8>,
    pub kind: EventKind,
}

/// Special owner value used in `Player::owners` for cells nobody has
/// loaded. Mirrors `app::NO_OWNER`.
pub const NO_OWNER: u8 = u8::MAX;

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
    /// Per-cell owner (warrior id) or `NO_OWNER`. Updated in
    /// `step_one` from `Core::write_log` so same-value writes are
    /// captured; snapshotted alongside Battle in `Recording` so
    /// seek-back restores attribution correctly.
    owners: Vec<u8>,
    /// Per-cell cycle tick when the cell was last written.
    /// `NEVER_TOUCHED` for cells written only during load (or not
    /// at all). Snapshotted alongside `owners`.
    last_touched: Vec<u64>,
    /// Baseline `owners` snapshot — what to restore on `restart`.
    initial_owners: Vec<u8>,
    /// Bounded ring of notable events (deaths, splits, round
    /// end). Grows in `step_one`; the ticker renders the last
    /// few. Not snapshotted — scrubbing back silently drops
    /// old-timeline events because they'd be misleading on
    /// replay (the events that happen after a seek are the only
    /// ones that still apply).
    events: std::collections::VecDeque<Event>,
    /// PC breakpoints. When any warrior's *next* PC lands on one
    /// of these after a step, we auto-pause.
    pc_breakpoints: std::collections::HashSet<u32>,
    /// Write breakpoints. When `Core::write_log` after a step
    /// contains any of these, we auto-pause.
    write_breakpoints: std::collections::HashSet<u32>,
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
        // The player attributes cell ownership (and detects write
        // breakpoints) from the core's write log, which is off by
        // default. Enable it before the first clone so every snapshot
        // and replayed battle inherits the flag.
        let mut battle = battle;
        battle
            .core_mut()
            .set_write_logging(crate::sim::WriteLogging::Enabled);
        let initial = battle.clone();
        let core_size = battle.core().size();

        // Seed owners from warriors' load positions + lengths.
        // These are the only cells with a meaningful owner at
        // tick 0 — everything else stays `NO_OWNER`.
        let mut owners = vec![NO_OWNER; core_size];
        for (wid, w) in battle.warriors().iter().enumerate() {
            let wid8 = wid as u8;
            for i in 0..w.length {
                let addr = (w.position + i) as usize % core_size;
                owners[addr] = wid8;
            }
        }
        let initial_owners = owners.clone();
        let last_touched = vec![NEVER_TOUCHED; core_size];

        let mut recording = Recording::new(ring_capacity);
        recording.push(Snapshot {
            tick: 0,
            battle: battle.clone(),
            owners: owners.clone(),
            last_touched: last_touched.clone(),
        });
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
            owners,
            last_touched,
            initial_owners,
            events: std::collections::VecDeque::with_capacity(64),
            pc_breakpoints: std::collections::HashSet::new(),
            write_breakpoints: std::collections::HashSet::new(),
        }
    }

    pub fn pc_breakpoints(&self) -> &std::collections::HashSet<u32> {
        &self.pc_breakpoints
    }

    pub fn write_breakpoints(&self) -> &std::collections::HashSet<u32> {
        &self.write_breakpoints
    }

    /// Toggle a PC breakpoint. Returns whether it is now set.
    pub fn toggle_pc_breakpoint(&mut self, addr: u32) -> bool {
        if !self.pc_breakpoints.insert(addr) {
            self.pc_breakpoints.remove(&addr);
            false
        } else {
            true
        }
    }

    /// Toggle a write breakpoint. Returns whether it is now set.
    pub fn toggle_write_breakpoint(&mut self, addr: u32) -> bool {
        if !self.write_breakpoints.insert(addr) {
            self.write_breakpoints.remove(&addr);
            false
        } else {
            true
        }
    }

    pub fn clear_breakpoints(&mut self) {
        self.pc_breakpoints.clear();
        self.write_breakpoints.clear();
    }

    /// Most recent events, newest-last, capped at the ring size.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.iter()
    }

    fn push_event(&mut self, ev: Event) {
        if self.events.len() == 64 {
            self.events.pop_front();
        }
        self.events.push_back(ev);
    }

    pub fn owners(&self) -> &[u8] {
        &self.owners
    }

    pub fn last_touched(&self) -> &[u64] {
        &self.last_touched
    }

    pub fn last_step_wid(&self) -> Option<u8> {
        self.last_step_wid
    }

    /// Ticks of every retained snapshot in `recording`. For the
    /// scrubber widget's faint tick overlay.
    pub fn snapshot_ticks(&self) -> impl Iterator<Item = u64> + '_ {
        self.recording.ticks()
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
        self.mode = Mode::Playing {
            rate_cps,
            accum: 0.0,
        };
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
                    owners: self.owners.clone(),
                    last_touched: self.last_touched.clone(),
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
        // `initial` baseline with fresh attribution.
        let (restore_battle, restore_tick, restore_owners, restore_last_touched) =
            match self.recording.nearest_at_or_before(target) {
                Some(snap) => (
                    snap.battle.clone(),
                    snap.tick,
                    snap.owners.clone(),
                    snap.last_touched.clone(),
                ),
                None => (
                    self.initial.clone(),
                    0u64,
                    self.initial_owners.clone(),
                    vec![NEVER_TOUCHED; self.initial.core().size()],
                ),
            };
        self.battle = restore_battle;
        self.current_tick = restore_tick;
        self.owners = restore_owners;
        self.last_touched = restore_last_touched;
        // Reset scheduler state: the snapshot was taken at the end
        // of some tick, so the next warrior to run is whichever
        // `starter` would pick at the top of a round. We re-seed
        // `next_wid` to 0 so the resumed round-robin matches what
        // the original forward run would have done at that tick.
        self.next_wid = 0;
        self.last_step_wid = None;
        self.events.clear();
        self.finished = Self::battle_finished(&self.battle);
        // Drop any snapshot strictly after target — they belong to
        // the old future timeline.
        self.recording.truncate_after(target);
        // Step forward to target; this re-populates owners/recency
        // for ticks `(restore_tick, target]`.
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
        self.owners.copy_from_slice(&self.initial_owners);
        self.last_touched.fill(NEVER_TOUCHED);
        self.events.clear();
        // Rebuild recording from scratch.
        self.recording = Recording::new(self.recording.capacity());
        self.recording.push(Snapshot {
            tick: 0,
            battle: self.battle.clone(),
            owners: self.owners.clone(),
            last_touched: self.last_touched.clone(),
        });
    }

    /// Advance the simulator by whatever fraction of a cycle the
    /// real-time delta `dt` at the current rate earns. Paused is a
    /// no-op. Returns the integer ticks consumed this call.
    pub fn tick(&mut self, dt: Duration) -> u64 {
        let Mode::Playing {
            rate_cps,
            mut accum,
        } = self.mode
        else {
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
                self.mode = Mode::Playing {
                    rate_cps,
                    accum: 0.0,
                };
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
                // Snapshot process count before stepping so we can
                // tell SPL (pool grew) from DAT (pool shrunk) from
                // plain continuation.
                let pool_before = self.battle.warriors()[wid].processes();

                self.battle.core_mut().clear_write_log();
                // `step_one` returns the PC that was executed; we
                // use it to flash the just-ran instruction even
                // when the op doesn't write (JMP, SPL without a
                // free slot, NOP, …).
                let executed_pc = self.battle.step_one(wid).map(|(pc, _, _)| pc);
                self.current_tick += 1;
                self.last_step_wid = Some(wid as u8);

                let writes = self.battle.core().write_log();
                let now = self.current_tick;
                let wid8 = wid as u8;
                for &addr in writes {
                    let i = addr as usize;
                    if i < self.owners.len() {
                        self.owners[i] = wid8;
                        self.last_touched[i] = now;
                    }
                }
                if let Some(pc) = executed_pc {
                    let i = pc as usize;
                    if i < self.last_touched.len() {
                        // Stamp even if no write occurred so the
                        // renderer's Age::Exec branch (now-touched
                        // == 0) lights this cell for one tick.
                        self.last_touched[i] = now;
                    }
                }

                // Emit events. `step_one` pops then optionally
                // pushes next PC(s): pool before = N pre-pop.
                // post-pop pool = N-1, then push(es) bring it up
                // to N (continuation), N+1 (SPL), or 0 (died).
                let pool_after = self.battle.warriors()[wid].processes();
                if pool_after == 0 {
                    self.push_event(Event {
                        tick: now,
                        wid: Some(wid8),
                        kind: EventKind::Death,
                    });
                } else if pool_after >= pool_before {
                    // Pre-step pool included the one that just ran.
                    // pool_after == pool_before means continuation
                    // (popped 1 and pushed 1); > means SPL pushed a
                    // second continuation.
                    if pool_after > pool_before {
                        self.push_event(Event {
                            tick: now,
                            wid: Some(wid8),
                            kind: EventKind::Split,
                        });
                    }
                }

                // Collect breakpoint hits first (shared-borrow
                // reads on core/warriors) then drain them into
                // events — side-steps the aliasing check that
                // `push_event` takes `&mut self`.
                let mut write_hits: Vec<u32> = Vec::new();
                if !self.write_breakpoints.is_empty() {
                    let mut fired: std::collections::HashSet<u32> =
                        std::collections::HashSet::new();
                    for &addr in self.battle.core().write_log() {
                        if self.write_breakpoints.contains(&addr) && fired.insert(addr) {
                            write_hits.push(addr);
                        }
                    }
                }
                let mut pc_hits: Vec<(u8, u32)> = Vec::new();
                if !self.pc_breakpoints.is_empty() {
                    for w in self.battle.warriors() {
                        if let Some(next_pc) = w.peek_head_pc() {
                            if self.pc_breakpoints.contains(&next_pc) {
                                pc_hits.push((w.id as u8, next_pc));
                            }
                        }
                    }
                }
                for addr in write_hits {
                    self.push_event(Event {
                        tick: now,
                        wid: Some(wid8),
                        kind: EventKind::WriteBreak(addr),
                    });
                    self.mode = Mode::Paused;
                }
                for (w, pc) in pc_hits {
                    self.push_event(Event {
                        tick: now,
                        wid: Some(w),
                        kind: EventKind::PcBreak(pc),
                    });
                    self.mode = Mode::Paused;
                }

                if Self::battle_finished(&self.battle) {
                    if !self.finished {
                        self.push_event(Event {
                            tick: now,
                            wid: None,
                            kind: EventKind::RoundEnd,
                        });
                    }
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
        let dwarf =
            assemble("ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n").unwrap();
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

    /// Regression for the two-imps-crossing bug: when one imp
    /// writes the identical MOV.I into a cell the other already
    /// owns, the target cell's owner must flip to the new writer.
    /// Without this, ownership "sticks" on whichever warrior
    /// reached the cell first — the exact symptom the user
    /// reported.
    #[test]
    fn two_imps_crossing_reattribute_same_value_writes() {
        let imp = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 64);
        b.load(Some("imp1".into()), &imp, 0, 100).unwrap();
        // Place imp2 close enough to imp1's path that they cross
        // quickly. imp2 seeded at 10 → by step 100 imp1 is writing
        // into cells 1..50 that imp2 already populated.
        b.load(Some("imp2".into()), &imp, 10, 100).unwrap();
        let mut p = Player::new(b, 0, 10_000, 128, 32);
        p.step_forward(100);
        let owners = p.owners();
        let wid0_count = owners.iter().filter(|&&o| o == 0).count();
        let wid1_count = owners.iter().filter(|&&o| o == 1).count();
        assert!(wid0_count > 0, "no cells owned by warrior 0");
        assert!(wid1_count > 0, "no cells owned by warrior 1");

        // The critical assertion: imp1's trail must extend *past*
        // its load position 0 into imp2's initial region. At tick
        // 100 imp1 should own cells ~0..50 (having moved forward
        // ~50 cycles). So cell 10 (originally imp2's load) should
        // now be owned by imp1 — proving the same-value overwrite
        // got reattributed.
        assert_eq!(
            owners[10], 0,
            "cell 10 still owned by warrior {}, expected warrior 0 after overwrite",
            owners[10]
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
        let dwarf =
            assemble("ADD.AB #4, $3\nMOV.AB #0, @2\nJMP.B $-2, #0\nDAT.F #0, #0\nEND\n").unwrap();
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
