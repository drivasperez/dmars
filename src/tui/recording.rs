//! Snapshot ring for rewind-and-replay.
//!
//! The Player deep-clones the `Battle` state every `snapshot_interval`
//! cycles and hands it here via [`Recording::push`]; the ring evicts the
//! oldest snapshot once it's full. Seeking back to an earlier cycle
//! restores the `Battle` from the nearest snapshot at-or-before the
//! target tick and the Player steps forward from there to the target.
//!
//! This file is intentionally storage-only — no simulator access, no
//! time arithmetic, no I/O. The Player owns all of that. Keeping this
//! layer small means property tests don't need to build a `Battle`
//! just to exercise ring behaviour.

use std::collections::VecDeque;

use crate::sim::Battle;

/// A frozen point in the simulation plus the attribution state the
/// TUI needs to re-paint the core grid.
///
/// `battle` is a deep clone of the simulator state (`Battle::clone()`
/// copies the core, warrior queues, and the P-space store).
/// `owners` and `last_touched` are parallel per-cell arrays that
/// record, respectively, which warrior most recently wrote each
/// address and at which tick. Without these, scrubbing back loses
/// the ability to correctly recolor cells that were written in
/// ticks `[0, snapshot_tick]` — the write events for those ticks
/// are implicit in the snapshot's cell state and can't be
/// reconstructed from replay alone.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub tick: u64,
    pub battle: Battle,
    pub owners: Vec<u8>,
    pub last_touched: Vec<u64>,
}

/// Ring buffer of snapshots ordered by `tick`. Invariants:
///   * `snapshots` is non-decreasing in `tick` (front = oldest).
///   * `len() <= max_snapshots`.
///   * `max_snapshots >= 1`.
///
/// Pushing a snapshot with `tick` strictly greater than the current
/// latest is the only legal mutation during normal playback;
/// [`Recording::truncate_after`] exists for the "user rewound and then
/// stepped forward" case, which invalidates snapshots past the new
/// head.
#[derive(Debug, Clone)]
pub struct Recording {
    snapshots: VecDeque<Snapshot>,
    max_snapshots: usize,
}

impl Recording {
    /// Build an empty recording with capacity for `max_snapshots`.
    /// The Player should push the tick-0 snapshot before the first
    /// step so `nearest_at_or_before(0)` always succeeds.
    pub fn new(max_snapshots: usize) -> Self {
        assert!(max_snapshots >= 1, "max_snapshots must be >= 1");
        Self {
            snapshots: VecDeque::with_capacity(max_snapshots),
            max_snapshots,
        }
    }

    /// Capacity of the ring.
    pub fn capacity(&self) -> usize {
        self.max_snapshots
    }

    /// Number of snapshots currently retained.
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// Tick of the oldest retained snapshot — the rewind floor. A
    /// caller cannot seek to any tick below this without re-running
    /// from the start.
    pub fn earliest_tick(&self) -> Option<u64> {
        self.snapshots.front().map(|s| s.tick)
    }

    /// Tick of the newest retained snapshot.
    pub fn latest_tick(&self) -> Option<u64> {
        self.snapshots.back().map(|s| s.tick)
    }

    /// Store `snapshot`, evicting the oldest if at capacity. Panics
    /// (debug) if `tick` is not strictly greater than the current
    /// latest — the ring's monotonicity invariant catches bugs where
    /// the Player pushes out-of-order.
    pub fn push(&mut self, snapshot: Snapshot) {
        if let Some(latest) = self.latest_tick() {
            debug_assert!(
                snapshot.tick > latest,
                "pushed snapshot tick {} must exceed latest {}",
                snapshot.tick,
                latest,
            );
        }
        if self.snapshots.len() == self.max_snapshots {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(snapshot);
    }

    /// Find the snapshot with the largest `tick <= target`. Returns
    /// `None` if all snapshots are strictly later than `target`
    /// (i.e. the target has been evicted from the window).
    ///
    /// Linear scan; at `max_snapshots = 512` this is ~1 µs and the
    /// call site (seek) runs at human rates, so the simplicity wins
    /// over a binary-search-in-VecDeque dance.
    pub fn nearest_at_or_before(&self, target: u64) -> Option<&Snapshot> {
        self.snapshots
            .iter()
            .rev()
            .find(|s| s.tick <= target)
    }

    /// Drop every snapshot with `tick > keep`. Used when the user
    /// rewinds and then resumes play: any snapshots from the future
    /// timeline are now stale (the newly-played branch may diverge if
    /// stepping is non-deterministic; in our case it *is*
    /// deterministic, but truncation keeps the invariant that
    /// snapshots in the ring match the active timeline).
    pub fn truncate_after(&mut self, keep: u64) {
        while self
            .snapshots
            .back()
            .map(|s| s.tick > keep)
            .unwrap_or(false)
        {
            self.snapshots.pop_back();
        }
    }

    /// Ticks of all retained snapshots, oldest-first. For tests and
    /// rendering the scrubber's faint tick marks.
    pub fn ticks(&self) -> impl Iterator<Item = u64> + '_ {
        self.snapshots.iter().map(|s| s.tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::Battle;

    /// Build a `Battle` we can deep-clone into snapshots. Test
    /// warriors keep it trivial — we only need `Clone` to exercise
    /// here, not the simulator.
    fn make_battle() -> Battle {
        let listing = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 8);
        b.load(None, &listing, 0, 100).unwrap();
        b
    }

    fn snap(tick: u64) -> Snapshot {
        Snapshot {
            tick,
            battle: make_battle(),
            owners: vec![],
            last_touched: vec![],
        }
    }

    #[test]
    fn fresh_recording_is_empty() {
        let r = Recording::new(4);
        assert_eq!(r.len(), 0);
        assert!(r.is_empty());
        assert_eq!(r.earliest_tick(), None);
        assert_eq!(r.latest_tick(), None);
    }

    #[test]
    fn push_retains_in_order() {
        let mut r = Recording::new(4);
        for t in [0u64, 100, 200, 300] {
            r.push(snap(t));
        }
        assert_eq!(r.earliest_tick(), Some(0));
        assert_eq!(r.latest_tick(), Some(300));
        assert_eq!(r.ticks().collect::<Vec<_>>(), vec![0, 100, 200, 300]);
    }

    #[test]
    fn push_evicts_oldest_at_capacity() {
        let mut r = Recording::new(3);
        for t in [0u64, 100, 200, 300, 400] {
            r.push(snap(t));
        }
        assert_eq!(r.len(), 3);
        assert_eq!(r.earliest_tick(), Some(200));
        assert_eq!(r.latest_tick(), Some(400));
        assert_eq!(r.ticks().collect::<Vec<_>>(), vec![200, 300, 400]);
    }

    #[test]
    fn nearest_at_or_before_finds_highest_matching() {
        let mut r = Recording::new(4);
        for t in [0u64, 100, 200, 300] {
            r.push(snap(t));
        }
        assert_eq!(r.nearest_at_or_before(0).map(|s| s.tick), Some(0));
        assert_eq!(r.nearest_at_or_before(99).map(|s| s.tick), Some(0));
        assert_eq!(r.nearest_at_or_before(100).map(|s| s.tick), Some(100));
        assert_eq!(r.nearest_at_or_before(250).map(|s| s.tick), Some(200));
        assert_eq!(r.nearest_at_or_before(9999).map(|s| s.tick), Some(300));
    }

    #[test]
    fn nearest_none_when_target_below_window() {
        let mut r = Recording::new(2);
        // Fill past capacity so earliest > 0.
        r.push(snap(0));
        r.push(snap(100));
        r.push(snap(200));
        // Ring now holds ticks 100 and 200.
        assert_eq!(r.earliest_tick(), Some(100));
        assert!(r.nearest_at_or_before(50).is_none());
    }

    #[test]
    fn truncate_after_drops_future_snapshots() {
        let mut r = Recording::new(8);
        for t in [0u64, 50, 100, 150, 200] {
            r.push(snap(t));
        }
        r.truncate_after(100);
        assert_eq!(r.ticks().collect::<Vec<_>>(), vec![0, 50, 100]);
        // Truncating to a point past the head is a no-op.
        r.truncate_after(999);
        assert_eq!(r.ticks().collect::<Vec<_>>(), vec![0, 50, 100]);
        // Truncating below the floor empties the ring.
        r.truncate_after(0);
        assert_eq!(r.ticks().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    #[should_panic(expected = "must exceed latest")]
    fn push_out_of_order_panics_in_debug() {
        let mut r = Recording::new(4);
        r.push(snap(100));
        r.push(snap(50));
    }

    #[test]
    #[should_panic(expected = "max_snapshots must be >= 1")]
    fn zero_capacity_rejected() {
        Recording::new(0);
    }

    /// Regression guard: if anything in the `Battle` chain starts
    /// sharing state via `Rc`/`Arc`/static (e.g. a future perf
    /// tweak), running one clone's simulator would corrupt the
    /// snapshotted version. We assert that stepping a clone leaves
    /// the snapshot untouched.
    #[test]
    fn snapshot_is_independent_of_live_battle() {
        let listing = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut live = Battle::new(8000, 100, 8);
        live.load(None, &listing, 0, 100).unwrap();

        let snap = Snapshot {
            tick: 0,
            battle: live.clone(),
            owners: vec![],
            last_touched: vec![],
        };
        // Advance the live battle.
        let _ = live.run_from(0);

        // Snapshot must be unchanged.
        assert_eq!(snap.battle.warriors()[0].processes(), 1);
        assert_eq!(snap.battle.warriors()[0].peek_head_pc(), Some(0));
        // And the two batters must now differ.
        assert_ne!(live, snap.battle);
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::Battle;
    use proptest::prelude::*;

    fn trivial_battle() -> Battle {
        let listing = assemble("DAT.F #0, #0\nEND\n").unwrap();
        let mut b = Battle::new(8000, 1000, 8);
        b.load(None, &listing, 0, 100).unwrap();
        b
    }

    proptest! {
        /// After pushing any monotonically increasing tick sequence,
        /// the retained snapshots are exactly the last `capacity` of
        /// them and `nearest_at_or_before` returns the expected value.
        #[test]
        fn ring_preserves_last_capacity(
            ticks in proptest::collection::vec(1u64..1_000_000, 1..64),
            capacity in 1usize..32,
        ) {
            // Make the input monotonically increasing.
            let mut sorted = ticks.clone();
            sorted.sort_unstable();
            sorted.dedup();

            let mut r = Recording::new(capacity);
            for t in &sorted {
                r.push(Snapshot {
                    tick: *t,
                    battle: trivial_battle(),
                    owners: vec![],
                    last_touched: vec![],
                });
            }

            let expected_tail: Vec<u64> = sorted
                .iter()
                .rev()
                .take(capacity)
                .copied()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            prop_assert_eq!(r.ticks().collect::<Vec<_>>(), expected_tail.clone());

            // nearest_at_or_before: for any target t, the returned
            // snapshot (if any) is the largest retained tick <= t.
            if !expected_tail.is_empty() {
                for &target in &[0u64, 1, *expected_tail.first().unwrap(), *expected_tail.last().unwrap(), 999_999_999] {
                    let got = r.nearest_at_or_before(target).map(|s| s.tick);
                    let expected = expected_tail
                        .iter()
                        .rev()
                        .find(|&&t| t <= target)
                        .copied();
                    prop_assert_eq!(got, expected);
                }
            }
        }
    }
}
