//! Redcode simulator: load assembled warriors into a core memory and execute
//! them under ICWS'94 semantics. Mirrors pmars `sim.c` enough to be
//! oracle-comparable, but uses Rust idioms (packed Cell, dispatch table,
//! per-warrior ring buffers).

pub mod cell;
pub mod core;
pub mod warrior;

pub use cell::{Cell, Mode, Modifier, Op};
pub use core::{Core, LoadError, LoadedWarrior};
pub use warrior::Warrior;
