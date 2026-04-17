//! Core memory: a `Vec<Cell>` of length `core_size`, initially all
//! `DAT.F #0, #0`. Provides loading of an assembled `ListingOutput` at a
//! given position and read access for trace output.

use crate::asm::listing::{ListingOutput, OrgTarget};
use crate::sim::cell::{Cell, CellDecodeError, cell_from_instruction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    cells: Vec<Cell>,
}

impl Core {
    pub fn new(core_size: usize) -> Self {
        assert!(core_size > 0, "core_size must be positive");
        Self {
            cells: vec![Cell::INITIAL; core_size],
        }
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
        assert!(matches!(core.load(&listing, 0, 2), Err(LoadError::TooLong { .. })));
    }
}
