#![allow(dead_code)]
#![allow(clippy::new_without_default)]

pub mod asm;
pub mod assembler;

pub use assembler::arith_eval::ArithmeticEvaluator;
pub use assembler::error::ArithmeticError;

mod show;
