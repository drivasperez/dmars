//! Per-warrior P-space: a small persistent memory that survives across
//! rounds in a multi-round battle. Indexed `idx mod pspace_size`; index
//! 0 is special — it aliases `last_result`, written by the simulator at
//! the end of each round to communicate survival info to the warrior.

#[derive(Debug, Clone)]
pub struct PSpace {
    cells: Box<[u32]>,
    /// Read/written when the (modulo'd) PSPACE index is 0. pmars sets
    /// this to `warriorsLeft` at end-of-round for surviving warriors,
    /// and to 0 for dead ones. Persists across rounds. Initialised to
    /// `coreSize - 1` (the "unlikely number" sentinel from pmars.c:416)
    /// so warriors can detect round 1 with `sne #-1, res`.
    pub last_result: u32,
}

impl PSpace {
    /// Build a new PSpace, with `last_result` seeded to `core_size - 1`
    /// to match pmars's first-round sentinel.
    pub fn new(size: usize, core_size: u32) -> Self {
        assert!(size > 0, "pspace_size must be positive");
        Self {
            cells: vec![0u32; size].into_boxed_slice(),
            last_result: core_size.saturating_sub(1),
        }
    }

    pub fn size(&self) -> usize {
        self.cells.len()
    }

    /// Read pspace[idx mod size]. Index 0 returns `last_result`.
    #[inline]
    pub fn read(&self, idx: u32) -> u32 {
        let i = (idx as usize) % self.cells.len();
        if i == 0 {
            self.last_result
        } else {
            self.cells[i]
        }
    }

    /// Write pspace[idx mod size]. Index 0 writes `last_result`.
    #[inline]
    pub fn write(&mut self, idx: u32, value: u32) {
        let i = (idx as usize) % self.cells.len();
        if i == 0 {
            self.last_result = value;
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
        let mut p = PSpace::new(8, 8000);
        p.last_result = 7;
        assert_eq!(p.read(0), 7);
        assert_eq!(p.read(8), 7); // wraps to 0
        p.write(16, 42);
        assert_eq!(p.last_result, 42);
    }

    #[test]
    fn other_indices_are_persistent_cells() {
        let mut p = PSpace::new(8, 8000);
        p.write(3, 99);
        assert_eq!(p.read(3), 99);
        assert_eq!(p.read(11), 99); // 11 % 8 == 3
        // last_result seeded to core_size - 1 (pmars's "first round" sentinel).
        assert_eq!(p.last_result, 7999);
    }
}
