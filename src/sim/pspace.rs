//! P-space storage for a battle.
//!
//! pmars lets warriors share their P-space cell arrays through the
//! `;pin N` directive: every warrior that declares the same pin value
//! reads and writes the same underlying cells. Warriors that omit PIN
//! get their own private slot. The per-warrior `last_result` register
//! (what `pspace[0]` aliases to) is *not* shared — it tracks the
//! individual warrior's last-round outcome.
//!
//! See pmars `pmars.c:pspace_init` for the allocation logic and
//! `global.h:pSpaceIDNumber`/`pSpaceIndex` for the two-level identity.
//!
//! Module boundary:
//! - `PSpaceStore` owns the shared cell arrays + slot-assignment map.
//!   It does *not* own `last_result` — that lives on the `Warrior`
//!   because it's always private and putting it there lets the step
//!   hot path reach it through a single mutable-warrior borrow.
//! - `PSpaceView<'a>` is a short-lived mutable view stitching one
//!   warrior's slot cells together with its `last_result`, created
//!   per-step for the executor.

/// Reserved slot value meaning "this warrior hasn't been assigned a
/// slot yet". Kept private to the module.
const UNASSIGNED_SLOT: usize = usize::MAX;

/// Tracks shared P-space cell arrays plus per-warrior `last_result`.
///
/// Storage layout:
/// - `slots[i]` is a cell array shared by every warrior whose
///   `warrior_slot[wid] == i`.
/// - `last_results[wid]` is the persisted per-warrior cell 0 across
///   rounds. During a round, the active value is cached on
///   `Warrior::last_result` for hot-path access; we copy it back here
///   at `Battle::finish` and restore it at `Battle::load` next round.
///
/// Pin values in `pin_to_slot` are remembered so that if the caller
/// rebuilds a `Battle` for a second round and re-loads warriors in the
/// same order, the pin→slot mapping is stable.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PSpaceStore {
    slots: Vec<Box<[u32]>>,
    last_results: Vec<u32>,
    warrior_slot: Vec<usize>,
    /// Pin value → slot index. Sorted insertion order; linear scan is
    /// faster than a HashMap at realistic warrior counts (≤ ~16).
    pin_to_slot: Vec<(i64, usize)>,
    pspace_size: usize,
    core_size: u32,
}

impl PSpaceStore {
    pub fn new(pspace_size: usize, core_size: u32) -> Self {
        assert!(pspace_size > 0, "pspace_size must be positive");
        Self {
            slots: Vec::new(),
            last_results: Vec::new(),
            warrior_slot: Vec::new(),
            pin_to_slot: Vec::new(),
            pspace_size,
            core_size,
        }
    }

    pub fn pspace_size(&self) -> usize {
        self.pspace_size
    }

    /// pmars's "unlikely number" sentinel (pmars.c:416) — the initial
    /// value of a warrior's `last_result` before round 1, used by
    /// warriors to detect the first round via `sne #-1, res`.
    pub fn initial_last_result(&self) -> u32 {
        self.core_size.saturating_sub(1)
    }

    /// Allocate P-space state for a new warrior. Returns
    /// `(warrior_id, slot_index)`. Warriors with matching `pin` values
    /// share a cell slot; `None` always gets a private slot. The slot
    /// index is cached on the `Warrior` so the hot path in `step` can
    /// skip the `warrior_slot[wid]` lookup.
    pub fn add_warrior(&mut self, pin: Option<i64>) -> (usize, usize) {
        let wid = self.warrior_slot.len();
        let slot = match pin {
            Some(p) => {
                if let Some(&(_, slot)) = self.pin_to_slot.iter().find(|(k, _)| *k == p) {
                    slot
                } else {
                    let slot = self.alloc_slot();
                    self.pin_to_slot.push((p, slot));
                    slot
                }
            }
            None => self.alloc_slot(),
        };
        self.warrior_slot.push(slot);
        self.last_results.push(self.initial_last_result());
        (wid, slot)
    }

    /// Snapshot of a warrior's `last_result` as last written (either
    /// by the round-end bookkeeping in `Battle::finish` or by the
    /// initial seed). Use this when rebuilding a `Battle` to restore
    /// the warrior's register at load time.
    pub fn last_result(&self, wid: usize) -> u32 {
        self.last_results[wid]
    }

    /// Called by `Battle::finish` to persist each warrior's in-round
    /// `last_result` back into the store ahead of the caller reclaiming
    /// it via `into_pspaces`.
    pub fn set_last_result(&mut self, wid: usize, value: u32) {
        self.last_results[wid] = value;
    }

    fn alloc_slot(&mut self) -> usize {
        let idx = self.slots.len();
        self.slots
            .push(vec![0u32; self.pspace_size].into_boxed_slice());
        idx
    }

    pub fn warrior_count(&self) -> usize {
        self.warrior_slot.len()
    }

    /// Slot index assigned to warrior `wid`. Use this when resuming a
    /// store from a prior round (where `add_warrior` was already
    /// called) to cache the slot on the freshly-built `Warrior`.
    pub fn warrior_slot(&self, wid: usize) -> usize {
        self.warrior_slot[wid]
    }

    /// Mutable access to a slot's cells. Callers pair this with a
    /// `&mut u32` for the warrior's `last_result` to construct a
    /// [`PSpaceView`]. Disjoint from the `warrior_slot` / `pin_to_slot`
    /// bookkeeping so multiple warriors can simultaneously hold views
    /// into different slots (the borrow checker handles this as long
    /// as slot indices differ).
    #[inline]
    pub fn cells_mut(&mut self, slot: usize) -> &mut [u32] {
        debug_assert_ne!(slot, UNASSIGNED_SLOT);
        &mut self.slots[slot]
    }

    /// For tests / diagnostics: snapshot of a warrior's shared cells.
    #[cfg(test)]
    pub fn cells(&self, wid: usize) -> &[u32] {
        &self.slots[self.warrior_slot[wid]]
    }

    /// True if two warriors share the same cell slot (pinned together).
    pub fn shares_pspace(&self, a: usize, b: usize) -> bool {
        self.warrior_slot[a] == self.warrior_slot[b]
    }
}

/// Short-lived mutable view into one warrior's P-space for the
/// executor. `cells[0]` is never read/written directly — index 0
/// always aliases `last_result` (pmars `get_pspace` / `set_pspace`).
///
/// Constructed per-step by `Battle` from a `&mut [u32]` slot (from
/// [`PSpaceStore::cells_mut`]) paired with the warrior's
/// `&mut last_result`. Split-field borrows keep both of these live
/// simultaneously without the store owning either outright.
pub struct PSpaceView<'a> {
    cells: &'a mut [u32],
    last_result: &'a mut u32,
}

impl<'a> PSpaceView<'a> {
    #[inline]
    pub fn new(cells: &'a mut [u32], last_result: &'a mut u32) -> Self {
        Self { cells, last_result }
    }
}

impl PSpaceView<'_> {
    #[inline]
    pub fn size(&self) -> usize {
        self.cells.len()
    }

    /// Read pspace[idx mod size]. Index 0 returns `last_result`.
    #[inline]
    pub fn read(&self, idx: u32) -> u32 {
        let i = (idx as usize) % self.cells.len();
        if i == 0 {
            *self.last_result
        } else {
            self.cells[i]
        }
    }

    /// Write pspace[idx mod size]. Index 0 writes `last_result`.
    #[inline]
    pub fn write(&mut self, idx: u32, value: u32) {
        let i = (idx as usize) % self.cells.len();
        if i == 0 {
            *self.last_result = value;
        } else {
            self.cells[i] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idx_zero_aliases_last_result() {
        let mut store = PSpaceStore::new(8, 8000);
        let (_, slot) = store.add_warrior(None);
        let mut last_result = 7;
        let v = PSpaceView::new(store.cells_mut(slot), &mut last_result);
        assert_eq!(v.read(0), 7);
        assert_eq!(v.read(8), 7); // wraps to 0
    }

    #[test]
    fn unpinned_warriors_have_private_cells() {
        let mut store = PSpaceStore::new(8, 8000);
        let (a, slot_a) = store.add_warrior(None);
        let (b, slot_b) = store.add_warrior(None);
        assert!(!store.shares_pspace(a, b));
        assert_ne!(slot_a, slot_b);

        let mut lr_a = 0;
        let mut lr_b = 0;
        PSpaceView::new(store.cells_mut(slot_a), &mut lr_a).write(3, 111);
        PSpaceView::new(store.cells_mut(slot_b), &mut lr_b).write(3, 222);
        assert_eq!(
            PSpaceView::new(store.cells_mut(slot_a), &mut lr_a).read(3),
            111
        );
        assert_eq!(
            PSpaceView::new(store.cells_mut(slot_b), &mut lr_b).read(3),
            222
        );
    }

    #[test]
    fn same_pin_shares_cells_but_not_last_result() {
        let mut store = PSpaceStore::new(8, 8000);
        let (a, slot_a) = store.add_warrior(Some(42));
        let (b, slot_b) = store.add_warrior(Some(42));
        assert!(store.shares_pspace(a, b));
        assert_eq!(slot_a, slot_b);

        // Shared cell write from a is visible to b.
        let mut lr_a = store.initial_last_result();
        let mut lr_b = store.initial_last_result();
        PSpaceView::new(store.cells_mut(slot_a), &mut lr_a).write(3, 777);
        assert_eq!(
            PSpaceView::new(store.cells_mut(slot_b), &mut lr_b).read(3),
            777
        );

        // last_result is per-warrior — write via index 0 only touches
        // `a`'s register.
        PSpaceView::new(store.cells_mut(slot_a), &mut lr_a).write(0, 1);
        assert_eq!(lr_a, 1);
        assert_eq!(lr_b, store.initial_last_result());
    }

    #[test]
    fn different_pins_do_not_share() {
        let mut store = PSpaceStore::new(8, 8000);
        let (a, _) = store.add_warrior(Some(1));
        let (b, _) = store.add_warrior(Some(2));
        assert!(!store.shares_pspace(a, b));
    }

    #[test]
    fn initial_last_result_is_core_size_minus_one() {
        let store = PSpaceStore::new(8, 8000);
        assert_eq!(store.initial_last_result(), 7999);
    }
}
