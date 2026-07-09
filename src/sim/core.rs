//! Core memory: a `Vec<Cell>` of length `core_size`, initially all
//! `DAT.F #0, #0`. Provides loading of an assembled `ListingOutput` at a
//! given position and read access for trace output.

use crate::asm::listing::{ListingOutput, OrgTarget};
use crate::sim::cell::{Cell, CellDecodeError, cell_from_instruction};

/// Whether [`Core::set`] records written addresses into the write log.
///
/// Logging exists for observers that need per-step write attribution
/// (the TUI player and the wasm bindings); those callers clear the log
/// every step, so it stays small. Headless paths (CLI `run`, benches,
/// tests) never read the log — and never clear it, so an always-on log
/// would grow by one entry per core write for an entire round
/// (megabytes of pushes + reallocs at ~75M instructions/sec, measured
/// at ~12% of round time). Logging therefore defaults to `Disabled`
/// and interactive front-ends opt in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteLogging {
    Disabled,
    Enabled,
}

#[derive(Debug, Clone)]
pub struct Core {
    cells: Vec<Cell>,
    /// Append-only log of addresses written via `set` while `logging`
    /// is `Enabled`. Not part of simulation semantics — it exists so
    /// the TUI's per-step attribution can see writes that don't
    /// change the bit pattern (two imps writing the identical MOV.I
    /// over each other's cells would otherwise look like no-ops to a
    /// diff-based observer). Clear it between the intervals you care
    /// about via [`Core::clear_write_log`].
    write_log: Vec<u32>,
    logging: WriteLogging,
}

// Two `Core`s are equal iff their cell arrays are. The `write_log`
// is a transient observation buffer — it diverges between clones
// that live through different code paths (e.g. a Recording snapshot
// vs. a Battle that went on to replay), but the simulation state
// those represent is identical, so equality has to ignore it.
impl PartialEq for Core {
    fn eq(&self, other: &Self) -> bool {
        self.cells == other.cells
    }
}
impl Eq for Core {}

impl Core {
    pub fn new(core_size: usize) -> Self {
        assert!(core_size > 0, "core_size must be positive");
        // Cells store operand values in 24-bit fields, so a value in
        // [0, core_size) must fit 24 bits.
        assert!(
            core_size as u64 <= crate::sim::cell::MAX_CORE_SIZE,
            "core_size {core_size} exceeds the {} maximum",
            crate::sim::cell::MAX_CORE_SIZE
        );
        Self {
            cells: vec![Cell::INITIAL; core_size],
            write_log: Vec::new(),
            logging: WriteLogging::Disabled,
        }
    }

    /// Switch write logging on or off. The flag survives `clone`, so
    /// enable it before snapshotting (the TUI player does this once
    /// at construction and every replayed clone inherits it).
    pub fn set_write_logging(&mut self, logging: WriteLogging) {
        self.logging = logging;
    }

    pub fn size(&self) -> usize {
        self.cells.len()
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    #[inline]
    pub fn get(&self, addr: u32) -> Cell {
        self.cells[addr as usize]
    }

    #[inline]
    pub fn set(&mut self, addr: u32, cell: Cell) {
        self.cells[addr as usize] = cell;
        if self.logging == WriteLogging::Enabled {
            self.write_log.push(addr);
        }
    }

    /// Addresses written since the last `clear_write_log` (or since
    /// construction). Order = chronological per the calls to `set`;
    /// duplicates are possible (the same cell can be written twice
    /// in one step via pre-dec / post-inc + destination).
    pub fn write_log(&self) -> &[u32] {
        &self.write_log
    }

    /// Reset the write log. The TUI's Player calls this before each
    /// `step_one` so the following read captures exactly one
    /// instruction's worth of writes.
    pub fn clear_write_log(&mut self) {
        self.write_log.clear();
    }

    /// Load a warrior at `position`. Returns the warrior's starting PC
    /// (position + ORG offset, mod core_size). Errors if the warrior is
    /// longer than `max_length` or fails to decode.
    pub fn load(
        &mut self,
        listing: &ListingOutput,
        position: u32,
        max_length: usize,
    ) -> Result<LoadedWarrior, LoadError> {
        if listing.instructions.is_empty() {
            return Err(LoadError::Empty);
        }
        if listing.instructions.len() > max_length {
            return Err(LoadError::TooLong {
                length: listing.instructions.len(),
                max: max_length,
            });
        }
        let core_size = self.cells.len() as u32;
        for (i, inst) in listing.instructions.iter().enumerate() {
            let cell = cell_from_instruction(inst, core_size as i64)?;
            let addr = (position + i as u32) % core_size;
            self.cells[addr as usize] = cell;
        }
        let org_offset: u32 = match &listing.org {
            Some(OrgTarget::Numeric(n)) => n.rem_euclid(core_size as i64) as u32,
            // Symbolic ORG shouldn't appear in encoded output, but if it does
            // (e.g. listing-mode), default to 0.
            Some(OrgTarget::Symbolic(_)) | None => 0,
        };
        let start_pc = (position + org_offset) % core_size;
        Ok(LoadedWarrior {
            position,
            length: listing.instructions.len() as u32,
            start_pc,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LoadedWarrior {
    pub position: u32,
    pub length: u32,
    pub start_pc: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("warrior is empty")]
    Empty,
    #[error("warrior length {length} exceeds max_length {max}")]
    TooLong { length: usize, max: usize },
    #[error(transparent)]
    Decode(#[from] CellDecodeError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    #[test]
    fn empty_core_is_dat_f() {
        let core = Core::new(16);
        for cell in core.cells() {
            assert_eq!(*cell, Cell::INITIAL);
        }
    }

    #[test]
    fn load_imp_at_zero() {
        // The simplest warrior: a single MOV that copies itself forward
        // ("imp"). org defaults to 0.
        let listing = assemble("MOV.I $0, $1\nEND\n").unwrap();
        let mut core = Core::new(8000);
        let loaded = core.load(&listing, 0, 100).unwrap();
        assert_eq!(loaded.position, 0);
        assert_eq!(loaded.length, 1);
        assert_eq!(loaded.start_pc, 0);
        assert_eq!(core.get(0).op(), crate::sim::Op::Mov);
        // Trailing cells untouched.
        assert_eq!(core.get(1), Cell::INITIAL);
    }

    #[test]
    fn load_at_offset_wraps() {
        let listing = assemble("MOV.I $0, $1\nMOV.I $0, $1\nEND\n").unwrap();
        let mut core = Core::new(8);
        let loaded = core.load(&listing, 7, 100).unwrap();
        assert_eq!(loaded.position, 7);
        assert_eq!(core.get(7).op(), crate::sim::Op::Mov);
        // Wraps to address 0.
        assert_eq!(core.get(0).op(), crate::sim::Op::Mov);
    }

    #[test]
    fn too_long_errors() {
        let listing = assemble("MOV.I $0, $1\nMOV.I $0, $1\nMOV.I $0, $1\nEND\n").unwrap();
        let mut core = Core::new(8000);
        assert!(matches!(
            core.load(&listing, 0, 2),
            Err(LoadError::TooLong { .. })
        ));
    }

    /// Regression: the TUI uses `write_log` to attribute cell
    /// ownership. A `set` that happens to write the same bit pattern
    /// that was already there (e.g. two imps stomping identical
    /// `MOV.I $0, $1` over each other's trail) must still be
    /// recorded — a diff-based observer would miss it. This was a
    /// real bug caught during M4 visual testing.
    #[test]
    fn set_identical_value_still_logs_the_write() {
        let mut core = Core::new(16);
        core.set_write_logging(WriteLogging::Enabled);
        let cell = Cell::INITIAL;
        core.set(5, cell);
        core.set(5, cell); // same bit pattern
        core.set(5, cell); // again
        assert_eq!(core.write_log(), &[5, 5, 5]);
    }

    /// Regression: logging defaults to `Disabled` so headless paths
    /// (CLI run, benches) don't accumulate an unbounded log — an
    /// always-on push in `set` measured at ~12% of round time.
    #[test]
    fn write_logging_is_off_by_default() {
        let mut core = Core::new(16);
        core.set(5, Cell::INITIAL);
        core.set(6, Cell::INITIAL);
        assert!(core.write_log().is_empty());
    }

    /// The logging flag survives `clone` — the TUI player relies on
    /// this for its snapshot/replay battles.
    #[test]
    fn write_logging_flag_survives_clone() {
        let mut core = Core::new(16);
        core.set_write_logging(WriteLogging::Enabled);
        let mut cloned = core.clone();
        cloned.set(1, Cell::INITIAL);
        assert_eq!(cloned.write_log(), &[1]);
    }

    #[test]
    fn clear_write_log_resets_but_keeps_cells() {
        let mut core = Core::new(16);
        core.set_write_logging(WriteLogging::Enabled);
        core.set(3, Cell::INITIAL);
        assert_eq!(core.write_log(), &[3]);
        core.clear_write_log();
        assert!(core.write_log().is_empty());
        assert_eq!(core.get(3), Cell::INITIAL);
    }

    #[test]
    fn write_log_ignored_by_equality() {
        // Two cores with the same cells but different write-log
        // histories must compare equal — the property test relies
        // on this for replay equivalence.
        let mut a = Core::new(16);
        let b = Core::new(16);
        a.set_write_logging(WriteLogging::Enabled);
        a.set(2, Cell::INITIAL);
        a.set(2, Cell::INITIAL);
        assert_eq!(a.write_log(), &[2, 2]);
        assert!(b.write_log().is_empty());
        assert_eq!(a, b);
    }
}
