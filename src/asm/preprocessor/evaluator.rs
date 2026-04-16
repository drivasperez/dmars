//! Arithmetic-expression evaluator for operand and directive expressions.
//!
//! pMARS resolves labels via textual substitution (`trav2` in `asm.c`) then
//! hands a purely numeric string to `eval_expr`. We follow the same model:
//! this module substitutes multi-character identifiers using a caller-supplied
//! lookup, then defers to the existing `ArithmeticEvaluator` for the actual
//! math.
//!
//! Single-character lowercase identifiers are left alone — they're treated
//! as `(a = 2)*a`-style evaluator-local register variables per ICWS'94.

use std::collections::HashMap;

use crate::assembler::arith_eval::ArithmeticEvaluator;
use crate::assembler::error::ArithmeticError;
use crate::assembler::lexer::Lexer;

#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    #[error("lex error: {0:?}")]
    Lex(String),
    #[error("arithmetic error: {0:?}")]
    Arith(ArithmeticError),
}

/// Look up multi-character identifiers. Values are substituted into the
/// expression text before it's handed to the arithmetic evaluator. A missing
/// lookup returns an error by default; caller may pre-filter idents they
/// know should be left literal.
pub trait Symbols {
    fn resolve(&self, name: &str) -> Option<i64>;
}

impl Symbols for HashMap<String, i64> {
    fn resolve(&self, name: &str) -> Option<i64> {
        self.get(name).copied()
    }
}

/// Evaluate an expression in the context of a symbol table. Multi-character
/// identifiers in `text` are replaced with their numeric values before the
/// arithmetic evaluator runs; single-character lowercase identifiers are
/// preserved as register names.
pub fn evaluate(text: &str, symbols: &impl Symbols) -> Result<i64, EvalError> {
    let substituted = substitute_identifiers(text, symbols)?;
    let tokens = Lexer::lex(&substituted)
        .map_err(|e| EvalError::Lex(format!("{e:?}")))?;
    ArithmeticEvaluator::evaluate(&substituted, &tokens).map_err(EvalError::Arith)
}

/// Walk `text` byte-by-byte, replace every multi-char ident with its
/// numeric substitution. Identifiers are detected the usual way:
/// `[A-Za-z_][A-Za-z0-9_]*`. Single-char idents pass through unchanged.
fn substitute_identifiers(text: &str, symbols: &impl Symbols) -> Result<String, EvalError> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let name = &text[start..i];
            // Substitute anything we know about (labels of any length,
            // predefined constants). Unknown identifiers pass through: single
            // chars become register variables in arith_eval, multi-char
            // unknowns will fail there with a clearer downstream error.
            match symbols.resolve(name) {
                Some(v) => {
                    // Parens keep unary signs from tangling with neighbours:
                    // `x-foo` where foo=-5 becomes `x-(-5)`, not `x--5`.
                    out.push('(');
                    out.push_str(&v.to_string());
                    out.push(')');
                }
                None => out.push_str(name),
            }
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    Ok(out)
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syms(pairs: &[(&str, i64)]) -> HashMap<String, i64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn single_number() {
        assert_eq!(evaluate("42", &syms(&[])).unwrap(), 42);
    }

    #[test]
    fn substitutes_multichar_ident() {
        assert_eq!(evaluate("count + 1", &syms(&[("count", 10)])).unwrap(), 11);
    }

    #[test]
    fn preserves_single_char_register() {
        // Registers evaluate to their assigned value; `(a = 2) * a`.
        assert_eq!(evaluate("(a=2)*a", &syms(&[])).unwrap(), 4);
    }

    #[test]
    fn wraps_negative_substitution() {
        // Ensure `x - foo` with foo = -5 doesn't parse as `x--5`.
        assert_eq!(evaluate("10 - foo", &syms(&[("foo", -5)])).unwrap(), 15);
    }

    #[test]
    fn unknown_symbol_passes_through() {
        // pmars's trav2 passes unknown idents through to eval_expr, which
        // then treats single-char ones as registers and errors on multi-char
        // ones. We do the same; test that a multi-char unknown produces a
        // downstream error (shape doesn't matter, just that it fails).
        assert!(evaluate("missing + 1", &syms(&[])).is_err());
    }

    #[test]
    fn complex_expression() {
        // Multi-char names substitute; single-char `a`/`b` would be treated
        // as evaluator-local registers (and error if unbound), which is the
        // pmars-compatible behaviour.
        assert_eq!(
            evaluate("(foo + bar) * 2", &syms(&[("foo", 3), ("bar", 4)])).unwrap(),
            14
        );
    }
}
