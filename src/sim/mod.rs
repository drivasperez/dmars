//! Redcode simulator: load assembled warriors into a core memory and execute
//! them under ICWS'94 semantics. Mirrors pmars `sim.c` enough to be
//! oracle-comparable, but uses Rust idioms (packed Cell, dispatch table,
//! per-warrior ring buffers).
//!
//! No `unsafe` is permitted in this module. The packed `Cell` decode
//! used to rely on `mem::transmute` (~1% faster); we picked safety
//! over a sub-2% sim throughput win.

#![forbid(unsafe_code)]

pub mod battle;
pub mod cell;
pub mod core;
pub mod exec;
pub mod pspace;
pub mod rng;
pub mod seed;
pub mod warrior;

pub use battle::{Battle, Outcome, RoundResult, run_round};
pub use cell::{Cell, Mode, Modifier, Op};
pub use core::{Core, LoadError, LoadedWarrior, WriteLogging};
pub use exec::{StepOutcome, disassemble, step};
pub use pspace::{PSpaceStore, PSpaceView};
pub use warrior::Warrior;
