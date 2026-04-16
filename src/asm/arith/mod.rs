//! Arithmetic expression evaluator. Parses and evaluates the full set of
//! operators pMARS's `eval_expr` accepts — arithmetic, comparison, logical,
//! and the `(a = 2)*a` register-variable idiom — plus a small lexer tuned
//! to that grammar.
//!
//! Used by `preprocessor::evaluator` to turn operand and directive-argument
//! text into numbers after the expander has substituted all macros.

pub mod error;
pub mod eval;
pub mod lexer;
pub mod types;
