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
//! - `PSpaceStore` owns all cell arrays + per-warrior last_results.
//! - `PSpaceView<'a>` is a short-lived mutable view into one warrior's
//!   slice of the store, created per-step for the executor. Size
//!   information is carried inline on the view so `step` doesn't need
//!   to reach back through `Battle`.

/// Reserved slot value meaning "this warrior hasn't been assigned a
/// slot yet". Kept private to the module.
const UNASSIGNED_SLOT: usize = usize::MAX;

/// Tracks shared P-space cell arrays plus per-warrior `last_result`.
///
/// Storage layout:
/// - `slots[i]` is a cell array shared by every warrior whose
///   `warrior_slot[wid] == i`.
/// - `last_results[wid]` is private.
///
/// Pin values in `pin_to_slot` are remembered so that if the caller
/// rebuilds a `Battle` for a second round and re-loads warriors in the
/// same order, the pin→slot mapping is stable.
#[derive(Debug, Clone, Default)]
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

    /// Allocate P-space state for a new warrior. Returns its warrior id.
    /// Warriors with matching `pin` values share a cell slot; `None`
    /// always gets a private slot.
    ///
    /// `last_result` is initialised to `core_size - 1`, matching pmars's
    /// "unlikely number" sentinel (pmars.c:416) that lets warriors
    /// detect round 1 via `sne #-1, res`.
    pub fn add_warrior(&mut self, pin: Option<i64>) -> usize {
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
        self.last_results
            .push(self.core_size.saturating_sub(1));
        wid
    }

    fn alloc_slot(&mut self) -> usize {
        let idx = self.slots.len();
        self.slots.push(vec![0u32; self.pspace_size].into_boxed_slice());
        idx
    }

    pub fn warrior_count(&self) -> usize {
        self.warrior_slot.len()
    }

    /// Mutable view for `step()`. Cells may be shared across warriors
    /// (via PIN); `last_result` is always private.
    pub fn view_mut(&mut self, wid: usize) -> PSpaceView<'_> {
        let slot = self.warrior_slot[wid];
        debug_assert_ne!(slot, UNASSIGNED_SLOT);
        PSpaceView {
            cells: &mut self.slots[slot],
            last_result: &mut self.last_results[wid],
        }
    }

    pub fn last_result(&self, wid: usize) -> u32 {
        self.last_results[wid]
    }

    pub fn set_last_result(&mut self, wid: usize, value: u32) {
        self.last_results[wid] = value;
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
pub struct PSpaceView<'a> {
    cells: &'a mut [u32],
    last_result: &'a mut u32,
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
        let w0 = store.add_warrior(None);
        store.set_last_result(w0, 7);
        let v = store.view_mut(w0);
        assert_eq!(v.read(0), 7);
        assert_eq!(v.read(8), 7); // wraps to 0
    }

    #[test]
    fn unpinned_warriors_have_private_cells() {
        let mut store = PSpaceStore::new(8, 8000);
        let a = store.add_warrior(None);
        let b = store.add_warrior(None);
        assert!(!store.shares_pspace(a, b));

        store.view_mut(a).write(3, 111);
        store.view_mut(b).write(3, 222);
        assert_eq!(store.view_mut(a).read(3), 111);
        assert_eq!(store.view_mut(b).read(3), 222);
    }

    #[test]
    fn same_pin_shares_cells_but_not_last_result() {
        let mut store = PSpaceStore::new(8, 8000);
        let a = store.add_warrior(Some(42));
        let b = store.add_warrior(Some(42));
        assert!(store.shares_pspace(a, b));

        // Shared cell write from a is visible to b.
        store.view_mut(a).write(3, 777);
        assert_eq!(store.view_mut(b).read(3), 777);

        // last_result is per-warrior — write via index 0 only touches
        // `a`'s register.
        store.view_mut(a).write(0, 1);
        assert_eq!(store.last_result(a), 1);
        // b's last_result is still the core_size-1 sentinel.
        assert_eq!(store.last_result(b), 7999);
    }

    #[test]
    fn different_pins_do_not_share() {
        let mut store = PSpaceStore::new(8, 8000);
        let a = store.add_warrior(Some(1));
        let b = store.add_warrior(Some(2));
        assert!(!store.shares_pspace(a, b));
    }

    #[test]
    fn last_result_seeded_to_core_size_minus_one() {
        let mut store = PSpaceStore::new(8, 8000);
        let w = store.add_warrior(None);
        assert_eq!(store.last_result(w), 7999);
    }
}
