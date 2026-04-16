//! Arithmetic-expression evaluator for operand and directive expressions.
//!
//! pMARS resolves labels via textual substitution (`trav2` in `asm.c`) then
//! hands a purely numeric string to `eval_expr`. Earlier versions of this
//! module mirrored that split — substitute identifiers into a new `String`,
//! re-lex via the legacy lexer, run the bytecode VM in `arith::eval`. That
//! chain allocates 3–5 heap structures per operand, and profiling showed
//! ~40% of corpus-assembly CPU time in `libsystem_malloc`.
//!
//! The current implementation is a single-pass Pratt parser: it walks the
//! input bytes, looks up identifiers via the `Symbols` trait, and evaluates
//! inline. No intermediate strings, no token vector, no bytecode.
//! Single-character lowercase identifiers are still treated as pmars
//! register variables (`(a = 2) * a`), with the register state held in a
//! fixed-size stack array rather than a `HashMap`.

use std::collections::HashMap;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EvalError {
    #[error("unexpected end of expression")]
    UnexpectedEof,
    #[error("unexpected character {0:?}")]
    UnexpectedChar(char),
    #[error("unknown symbol '{0}'")]
    UnknownSymbol(String),
    #[error("unbound register '{0}'")]
    UnboundRegister(char),
    #[error("mismatched parenthesis")]
    MismatchedParen,
    #[error("division by zero")]
    DivisionByZero,
    #[error("overflow")]
    Overflow,
    #[error("invalid number literal '{0}'")]
    InvalidNumber(String),
    #[error("invalid assignment target")]
    InvalidAssignment,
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
/// identifiers and any single-char symbols the caller provides are resolved
/// via `symbols`; unresolved single lowercase letters are treated as
/// evaluator-local register variables.
pub fn evaluate(text: &str, symbols: &impl Symbols) -> Result<i64, EvalError> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        pos: 0,
        symbols,
        registers: [None; 26],
    };
    let result = parser.expr(0)?;
    parser.skip_ws();
    // Extra trailing content is pmars-legal (it stops at operand boundaries);
    // arith_eval's old behaviour was the same and several corpus warriors
    // rely on it.
    Ok(result)
}

struct Parser<'a, S: Symbols + ?Sized> {
    bytes: &'a [u8],
    pos: usize,
    symbols: &'a S,
    registers: [Option<i64>; 26],
}

impl<'a, S: Symbols + ?Sized> Parser<'a, S> {
    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline]
    fn peek2(&self) -> Option<u8> {
        self.bytes.get(self.pos + 1).copied()
    }

    #[inline]
    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Pratt parse with minimum binding power.
    fn expr(&mut self, min_bp: u8) -> Result<i64, EvalError> {
        let mut lhs = self.primary()?;
        loop {
            self.skip_ws();
            let Some(op) = self.peek_infix() else { break };
            let (lbp, rbp) = op.bp();
            if lbp < min_bp {
                break;
            }
            self.advance_op(op);
            let rhs = self.expr(rbp)?;
            lhs = apply(lhs, op, rhs)?;
        }
        Ok(lhs)
    }

    fn primary(&mut self) -> Result<i64, EvalError> {
        self.skip_ws();
        match self.peek() {
            None => Err(EvalError::UnexpectedEof),
            Some(b'(') => {
                self.pos += 1;
                let v = self.expr(0)?;
                self.skip_ws();
                match self.peek() {
                    Some(b')') => {
                        self.pos += 1;
                        Ok(v)
                    }
                    _ => Err(EvalError::MismatchedParen),
                }
            }
            Some(b'-') => {
                self.pos += 1;
                let v = self.expr(UNARY_BP)?;
                v.checked_neg().ok_or(EvalError::Overflow)
            }
            Some(b'+') => {
                self.pos += 1;
                self.expr(UNARY_BP)
            }
            Some(b'!') => {
                self.pos += 1;
                let v = self.expr(UNARY_BP)?;
                Ok(if v == 0 { 1 } else { 0 })
            }
            Some(b) if b.is_ascii_digit() => self.number(),
            Some(b) if is_ident_start(b) => self.ident_or_register(),
            Some(b) => Err(EvalError::UnexpectedChar(b as char)),
        }
    }

    fn number(&mut self) -> Result<i64, EvalError> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        // Safe: digits are ASCII.
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap();
        s.parse::<i64>()
            .map_err(|_| EvalError::InvalidNumber(s.to_string()))
    }

    fn ident_or_register(&mut self) -> Result<i64, EvalError> {
        let start = self.pos;
        self.pos += 1;
        while let Some(b) = self.peek() {
            if is_ident_continue(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
        let bytes = &self.bytes[start..self.pos];
        // Safe: idents are ASCII-only.
        let name = std::str::from_utf8(bytes).unwrap();

        // Symbol-table lookup takes precedence: labels, EQU-numeric names,
        // and predefined constants all flow through here.
        if let Some(v) = self.symbols.resolve(name) {
            return Ok(v);
        }

        // Single-char lowercase fallthrough is a pmars register variable.
        if bytes.len() == 1 && bytes[0].is_ascii_lowercase() {
            let r = (bytes[0] - b'a') as usize;
            // Check for immediate assignment `x = expr`.
            self.skip_ws();
            if self.peek() == Some(b'=') && self.peek2() != Some(b'=') {
                self.pos += 1;
                let value = self.expr(ASSIGN_RIGHT_BP)?;
                self.registers[r] = Some(value);
                return Ok(value);
            }
            return self.registers[r].ok_or(EvalError::UnboundRegister(bytes[0] as char));
        }

        Err(EvalError::UnknownSymbol(name.to_string()))
    }

    fn peek_infix(&self) -> Option<Op> {
        let a = self.peek()?;
        let b = self.peek2();
        Some(match (a, b) {
            (b'&', Some(b'&')) => Op::And,
            (b'|', Some(b'|')) => Op::Or,
            (b'=', Some(b'=')) => Op::Eq,
            (b'!', Some(b'=')) => Op::Ne,
            (b'<', Some(b'=')) => Op::Le,
            (b'>', Some(b'=')) => Op::Ge,
            (b'<', _) => Op::Lt,
            (b'>', _) => Op::Gt,
            (b'+', _) => Op::Add,
            (b'-', _) => Op::Sub,
            (b'*', _) => Op::Mul,
            (b'/', _) => Op::Div,
            (b'%', _) => Op::Mod,
            _ => return None,
        })
    }

    fn advance_op(&mut self, op: Op) {
        self.pos += match op {
            Op::And | Op::Or | Op::Eq | Op::Ne | Op::Le | Op::Ge => 2,
            _ => 1,
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

// Binding powers mirror pmars's `eval_expr` / our prior `arith_eval`:
//   assignment (=)          right-assoc, bp 1
//   logical OR (||)         left-assoc,  bp 2
//   logical AND (&&)        left-assoc,  bp 3
//   comparison              left-assoc,  bp 4
//   add/sub                 left-assoc,  bp 5
//   mul/div/mod             left-assoc,  bp 6
//   unary (+ - !)                        bp 7
const ASSIGN_RIGHT_BP: u8 = 1;
const UNARY_BP: u8 = 7;

impl Op {
    /// Left-, right-binding-power pair. Left is used by the parent call to
    /// decide whether to keep chaining; right is passed into the recursive
    /// call for the RHS.
    fn bp(self) -> (u8, u8) {
        match self {
            Op::Or => (2, 3),
            Op::And => (3, 4),
            Op::Lt | Op::Gt | Op::Le | Op::Ge | Op::Eq | Op::Ne => (4, 5),
            Op::Add | Op::Sub => (5, 6),
            Op::Mul | Op::Div | Op::Mod => (6, 7),
        }
    }
}

fn apply(a: i64, op: Op, b: i64) -> Result<i64, EvalError> {
    match op {
        Op::Add => a.checked_add(b).ok_or(EvalError::Overflow),
        Op::Sub => a.checked_sub(b).ok_or(EvalError::Overflow),
        Op::Mul => a.checked_mul(b).ok_or(EvalError::Overflow),
        Op::Div => {
            if b == 0 {
                Err(EvalError::DivisionByZero)
            } else {
                a.checked_div(b).ok_or(EvalError::Overflow)
            }
        }
        Op::Mod => {
            if b == 0 {
                Err(EvalError::DivisionByZero)
            } else {
                a.checked_rem(b).ok_or(EvalError::Overflow)
            }
        }
        Op::Lt => Ok(i64::from(a < b)),
        Op::Gt => Ok(i64::from(a > b)),
        Op::Le => Ok(i64::from(a <= b)),
        Op::Ge => Ok(i64::from(a >= b)),
        Op::Eq => Ok(i64::from(a == b)),
        Op::Ne => Ok(i64::from(a != b)),
        Op::And => Ok(i64::from(a != 0 && b != 0)),
        Op::Or => Ok(i64::from(a != 0 || b != 0)),
    }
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
        assert_eq!(evaluate("(a=2)*a", &syms(&[])).unwrap(), 4);
    }

    #[test]
    fn chained_assignment() {
        // `a = b = 5` — right-associative.
        assert_eq!(evaluate("a = b = 5", &syms(&[])).unwrap(), 5);
    }

    #[test]
    fn arithmetic_precedence() {
        assert_eq!(evaluate("2 + 3 * 4", &syms(&[])).unwrap(), 14);
        assert_eq!(evaluate("(2 + 3) * 4", &syms(&[])).unwrap(), 20);
    }

    #[test]
    fn logical_and_comparison() {
        assert_eq!(evaluate("5 > 3 && 2 < 4", &syms(&[])).unwrap(), 1);
        assert_eq!(evaluate("5 == 5 || 1 == 2", &syms(&[])).unwrap(), 1);
    }

    #[test]
    fn unary_ops() {
        assert_eq!(evaluate("-5 + 3", &syms(&[])).unwrap(), -2);
        assert_eq!(evaluate("!0", &syms(&[])).unwrap(), 1);
        assert_eq!(evaluate("!!5", &syms(&[])).unwrap(), 1);
    }

    #[test]
    fn unknown_symbol_errors() {
        assert!(matches!(
            evaluate("missing + 1", &syms(&[])),
            Err(EvalError::UnknownSymbol(s)) if s == "missing"
        ));
    }

    #[test]
    fn division_by_zero() {
        assert!(matches!(
            evaluate("5 / 0", &syms(&[])),
            Err(EvalError::DivisionByZero)
        ));
    }

    #[test]
    fn mod_trailing_tokens_ignored() {
        // Same tolerant-trailing behaviour as pmars's eval_expr: excess
        // tokens after a successful parse don't error.
        assert_eq!(evaluate("3 + 4 extra garbage", &syms(&[])).unwrap_or(-1), 7);
    }

    #[test]
    fn wraps_negative_substitution() {
        // The old textual-substitution path parenthesised negatives so
        // `x - foo` where foo=-5 became `x - (-5)`. Our Pratt parser
        // handles this naturally (symbol returns -5, binary op is Sub).
        assert_eq!(evaluate("10 - foo", &syms(&[("foo", -5)])).unwrap(), 15);
    }
}
