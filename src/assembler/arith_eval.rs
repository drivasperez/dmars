//! Arithmetic expression evaluator with support for operators, parentheses, and register variables.
//!
//! This module provides a complete arithmetic expression evaluator that can parse and evaluate
//! mathematical expressions with the following features:
//!
//! ## Supported Operators
//! - **Arithmetic**: `+`, `-`, `*`, `/`, `%` (addition, subtraction, multiplication, division, modulo)
//! - **Comparison**: `==`, `!=`, `<`, `>`, `<=`, `>=` (returns 1 for true, 0 for false)
//! - **Logical**: `&&`, `||`, `!` (logical AND, OR, NOT with truthy semantics)
//! - **Unary**: `-`, `!` (negation, logical NOT)
//! - **Assignment**: `=` (right-associative, assigns to register variables)
//!
//! ## Operator Precedence (highest to lowest)
//! 1. Unary operators (`-`, `!`)
//! 2. Multiplication, division, modulo (`*`, `/`, `%`)
//! 3. Addition, subtraction (`+`, `-`)
//! 4. Comparison operators (`<`, `>`, `<=`, `>=`, `==`, `!=`)
//! 5. Logical AND (`&&`)
//! 6. Logical OR (`||`)
//! 7. Assignment (`=`, right-associative)
//!
//! ## Register Variables
//! Single lowercase letters `a` through `z` can be used as variables. Assignment is done with `=`
//! and returns the assigned value, allowing for chained assignments like `a=b=5`.
//!
//! ## Examples
//! ```
//! use dmars::ArithmeticEvaluator;
//! use dmars::assembler::lexer::{Lexer, TokenBuffer};
//!
//! // Basic arithmetic
//! let token_buffer = Lexer::lex("2 + 3 * 4").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 14);
//! let token_buffer = Lexer::lex("(2 + 3) * 4").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 20);
//!
//! // Comparisons and logical operations
//! let token_buffer = Lexer::lex("5 > 3").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 1);
//! let token_buffer = Lexer::lex("1 && 0").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 0);
//! let token_buffer = Lexer::lex("!0").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 1);
//!
//! // Register variables
//! let token_buffer = Lexer::lex("(a=2)*a").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 4);
//! let token_buffer = Lexer::lex("a=b=5").unwrap();
//! let tokens = token_buffer.tokens();
//! assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 5);
//! ```
//!
//! ## Error Handling
//! The evaluator will return errors when it encounters:
//! - **Parse errors**: Invalid syntax, unexpected tokens, mismatched parentheses
//! - **Evaluation errors**: Division by zero, integer overflow/underflow, unbound registers
//! - **Lexer errors**: Invalid characters or incomplete operators

use std::fmt;

use crate::assembler::lexer::{Token, TokenBuffer, TokenKind};
use crate::assembler::types::{ArithmeticError, EvalError, ParserError};

/// A stateless arithmetic expression evaluator.
///
/// `ArithmeticEvaluator` provides a single static method to parse and evaluate arithmetic
/// expressions. Each evaluation creates a fresh register context, so evaluations are
/// independent of each other.
///
/// # Examples
///
/// Basic arithmetic operations:
/// ```
/// use dmars::ArithmeticEvaluator;
/// use dmars::assembler::lexer::Lexer;
///
/// let token_buffer = Lexer::lex("2 + 3").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 5);
/// let token_buffer = Lexer::lex("10 / 2").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 5);
/// let token_buffer = Lexer::lex("2 * 3 + 4").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 10);
/// ```
///
/// Expressions with parentheses:
/// ```
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// let token_buffer = Lexer::lex("(2 + 3) * 4").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 20);
/// let token_buffer = Lexer::lex("2 * (3 + 4)").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 14);
/// ```
///
/// Comparison and logical operations:
/// ```
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// let token_buffer = Lexer::lex("5 > 3").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 1);
/// let token_buffer = Lexer::lex("2 == 2").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 1);
/// let token_buffer = Lexer::lex("1 && 0").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 0);
/// let token_buffer = Lexer::lex("!0").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 1);
/// ```
///
/// Register variables and assignment:
/// ```
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// let token_buffer = Lexer::lex("a = 5").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 5);
/// let token_buffer = Lexer::lex("(a=2)*a").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 4);
/// let token_buffer = Lexer::lex("a=b=c=7").unwrap();
/// let tokens = token_buffer.tokens();
/// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 7);
/// ```
///
/// # Errors
///
/// Returns `ArithmeticError` for various error conditions:
///
/// ```should_panic
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// // Division by zero
/// let token_buffer = Lexer::lex("5 / 0").unwrap();
/// let tokens = token_buffer.tokens();
/// ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap();
/// ```
///
/// ```should_panic
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// // Unbound register
/// let token_buffer = Lexer::lex("a + 1").unwrap();
/// let tokens = token_buffer.tokens();
/// ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap();
/// ```
///
/// ```should_panic
/// # use dmars::ArithmeticEvaluator;
/// # use dmars::assembler::lexer::Lexer;
/// // Invalid syntax
/// let token_buffer = Lexer::lex("2 +").unwrap();
/// let tokens = token_buffer.tokens();
/// ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap();
/// ```
pub struct ArithmeticEvaluator;

impl ArithmeticEvaluator {
    /// Evaluates an arithmetic expression from a lexer.
    ///
    /// Parses the input from a lexer as an arithmetic expression and evaluates it, returning
    /// the result as an `i64` value. Each call creates a fresh register context.
    ///
    /// # Arguments
    ///
    /// * `input` - A mutable reference to a lexer containing the arithmetic expression to evaluate
    ///
    /// # Returns
    ///
    /// * `Ok(i64)` - The evaluated result of the expression
    /// * `Err(ArithmeticError)` - Error information if parsing or evaluation fails
    ///
    /// # Examples
    ///
    /// ```
    /// use dmars::ArithmeticEvaluator;
    /// use dmars::assembler::lexer::Lexer;
    ///
    /// // Simple arithmetic
    /// let token_buffer = Lexer::lex("3 + 4").unwrap();
    /// let tokens = token_buffer.tokens();
    /// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 7);
    ///
    /// // With operator precedence
    /// let token_buffer = Lexer::lex("2 + 3 * 4").unwrap();
    /// let tokens = token_buffer.tokens();
    /// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 14);
    ///
    /// // With register assignment
    /// let token_buffer = Lexer::lex("(x=10) / 2").unwrap();
    /// let tokens = token_buffer.tokens();
    /// assert_eq!(ArithmeticEvaluator::evaluate(&token_buffer, tokens).unwrap(), 5);
    /// ```
    pub fn evaluate<'a>(
        buffer: &TokenBuffer<'a>,
        input: &'a [Token],
    ) -> Result<i64, ArithmeticError> {
        let instructions = Parser::parse(buffer, input)?;
        let mut registers = Registers::new();
        let result = execute_instructions(&instructions, &mut registers)?;
        Ok(result)
    }
}

#[inline(always)]
fn parse_int(ident: &str) -> i64 {
    let mut value = 0;
    for c in ident.chars() {
        value = value * 10 + c.to_digit(10).unwrap() as i64;
    }

    value
}

/// Executes a sequence of bytecode instructions using a stack-based virtual machine.
fn execute_instructions(
    instructions: &[Instruction],
    registers: &mut Registers,
) -> Result<i64, EvalError> {
    // Pre-allocate stack based on instruction count (worst case: all pushes)
    let mut stack = Vec::with_capacity(instructions.len());

    for &instruction in instructions {
        match instruction {
            Instruction::Push(val) => {
                stack.push(val);
            }
            Instruction::LoadReg(reg) => {
                let value = registers.get(reg)?;
                stack.push(value);
            }
            Instruction::StoreReg(reg) => {
                let value = stack.pop().ok_or(EvalError::InvalidOperator)?;
                registers.set(reg, value)?;
                stack.push(value); // Leave value on stack for expressions like (a=5)*2
            }
            Instruction::BinaryOp(op) => {
                let b = stack.pop().ok_or(EvalError::InvalidOperator)?;
                let a = stack.pop().ok_or(EvalError::InvalidOperator)?;
                let result = calc_binary(a, b, op)?;
                stack.push(result);
            }
            Instruction::UnaryOp(op) => {
                let a = stack.pop().ok_or(EvalError::InvalidOperator)?;
                let result = calc_unary(a, op)?;
                stack.push(result);
            }
        }
    }

    // Final result should be the only value left on stack
    match stack.len() {
        1 => Ok(stack[0]),
        0 => Err(EvalError::InvalidOperator),
        _ => Err(EvalError::InvalidOperator), // Multiple values left indicates malformed expression
    }
}

fn left_assoc(p: u8) -> (u8, u8) {
    (p, p + 1)
}

fn right_assoc(p: u8) -> (u8, u8) {
    (p + 1, p)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryOp {
    Eq,
    Ne,
    Gte,
    Lte,
    And,
    Or,
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Gt,
    Lt,
    Assign,
}

impl BinaryOp {
    pub fn infix_binding_power(&self) -> (u8, u8) {
        match self {
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => left_assoc(6),
            BinaryOp::Add | BinaryOp::Sub => left_assoc(5),
            BinaryOp::Gt
            | BinaryOp::Lt
            | BinaryOp::Gte
            | BinaryOp::Lte
            | BinaryOp::Eq
            | BinaryOp::Ne => left_assoc(4),
            BinaryOp::And => left_assoc(3),
            BinaryOp::Or => left_assoc(2),
            BinaryOp::Assign => right_assoc(1), // Lowest precedence, right-associative
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Neg, // Unary minus
    Not, // Unary NOT
}

impl UnaryOp {
    pub fn prefix_binding_power(&self) -> u8 {
        match self {
            UnaryOp::Neg | UnaryOp::Not => 7, // Higher than all binary operators
        }
    }
}

impl fmt::Display for BinaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BinaryOp::Eq => write!(f, "=="),
            BinaryOp::Ne => write!(f, "!="),
            BinaryOp::Gte => write!(f, ">="),
            BinaryOp::Lte => write!(f, "<="),
            BinaryOp::And => write!(f, "&&"),
            BinaryOp::Or => write!(f, "||"),
            BinaryOp::Mul => write!(f, "*"),
            BinaryOp::Div => write!(f, "/"),
            BinaryOp::Mod => write!(f, "%"),
            BinaryOp::Add => write!(f, "+"),
            BinaryOp::Sub => write!(f, "-"),
            BinaryOp::Gt => write!(f, ">"),
            BinaryOp::Lt => write!(f, "<"),
            BinaryOp::Assign => write!(f, "="),
        }
    }
}

impl fmt::Display for UnaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnaryOp::Neg => write!(f, "-"),
            UnaryOp::Not => write!(f, "!"),
        }
    }
}

fn truthy(value: i64) -> bool {
    value != 0
}

fn calc_binary(x: i64, y: i64, op: BinaryOp) -> Result<i64, EvalError> {
    use BinaryOp::*;

    match op {
        Add => x.checked_add(y).ok_or({
            if x < 0 && y < 0 {
                EvalError::Underflow
            } else {
                EvalError::Overflow
            }
        }),
        Sub => x.checked_sub(y).ok_or({
            if x < y {
                EvalError::Underflow
            } else {
                EvalError::Overflow
            }
        }),
        Div => x.checked_div(y).ok_or(EvalError::DivisionByZero),
        Mul => x.checked_mul(y).ok_or(EvalError::Overflow),
        Mod => x.checked_rem(y).ok_or(EvalError::DivisionByZero),
        And => Ok((truthy(x) && truthy(y)).into()),
        Or => Ok((truthy(x) || truthy(y)).into()),
        Eq => Ok((x == y).into()),
        Ne => Ok((x != y).into()),
        Gte => Ok((x >= y).into()),
        Lte => Ok((x <= y).into()),
        Gt => Ok((x > y).into()),
        Lt => Ok((x < y).into()),
        Assign => Err(EvalError::InvalidOperator), // Assignment handled in Expr::evaluate
    }
}

fn calc_unary(x: i64, op: UnaryOp) -> Result<i64, EvalError> {
    use UnaryOp::*;
    match op {
        Neg => {
            // For unary minus, simply negate the value
            // Fails if the result is i64::MIN (goes to i64::MAX and overflows)
            x.checked_neg().ok_or(EvalError::Overflow)
        }
        Not => Ok(if truthy(x) { 0 } else { 1 }),
    }
}

#[derive(Debug, Clone)]
pub struct Registers {
    registers: [Option<i64>; 26],
}

impl Registers {
    pub fn new() -> Self {
        Registers {
            registers: [None; 26],
        }
    }

    pub fn get(&self, name: char) -> Result<i64, EvalError> {
        if !name.is_ascii_lowercase() {
            return Err(EvalError::UnboundRegister(name));
        }

        let index = (name as u8 - b'a') as usize;
        self.registers[index].ok_or(EvalError::UnboundRegister(name))
    }

    pub fn set(&mut self, name: char, value: i64) -> Result<i64, EvalError> {
        if !name.is_ascii_lowercase() {
            return Err(EvalError::UnboundRegister(name));
        }

        let index = (name as u8 - b'a') as usize;
        self.registers[index] = Some(value);
        Ok(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Instruction {
    Push(i64),          // Push literal value onto stack
    LoadReg(char),      // Push register value onto stack
    StoreReg(char),     // Pop value, store in register, push value back
    BinaryOp(BinaryOp), // Pop two values, apply op, push result
    UnaryOp(UnaryOp),   // Pop value, apply op, push result
}

// Lookup table for single-character tokens

struct Parser<'a> {
    token_buffer: &'a TokenBuffer<'a>,
    tokens: &'a [Token],
    instructions: Vec<Instruction>,
    pos: usize,
}

impl<'a> Parser<'a> {
    pub fn new(buffer: &'a TokenBuffer, input: &'a [Token]) -> Self {
        // Pre-allocate instructions vec based on rough estimate of input length
        Parser {
            token_buffer: buffer,
            tokens: input,
            instructions: Vec::new(),
            pos: 0,
        }
    }

    pub fn parse(
        buffer: &'a TokenBuffer,
        input: &'a [Token],
    ) -> Result<Vec<Instruction>, ParserError> {
        let mut parser = Parser::new(buffer, input);
        parser.expr_bp(0)?;

        // Return the parsed instructions, ignoring any remaining tokens
        Ok(parser.instructions)
    }

    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        tok
    }

    fn peek(&mut self) -> Option<Token> {
        self.tokens.get(self.pos).cloned()
    }

    fn expr_bp(&mut self, min_bp: u8) -> Result<(), ParserError> {
        let next_token = match self.next() {
            Some(token) => token,
            None => {
                return Err(ParserError::UnexpectedToken(
                    "unexpected end of input".to_string(),
                ));
            }
        };

        // Emit instruction for the left-hand side (primary expression)
        match self.token_buffer.token_kind(next_token) {
            TokenKind::Number => {
                let ident = self.token_buffer.token_value(next_token);
                // TODO: Always an int, can handle faster
                self.instructions.push(Instruction::Push(parse_int(ident)));
            }
            TokenKind::Identifier => {
                // Must be a single lower-case character
                let ident = self.token_buffer.token_value(next_token);
                if ident.len() != 1 {
                    return Err(ParserError::UnexpectedToken(ident.to_string()));
                }

                let c = ident.chars().next().unwrap();
                if !c.is_ascii_lowercase() {
                    return Err(ParserError::UnexpectedToken(ident.to_string()));
                }

                self.instructions.push(Instruction::LoadReg(c));
            }
            TokenKind::LeftParen => {
                self.expr_bp(0)?;
                match self.next() {
                    Some(token) => match self.token_buffer.token_kind(token) {
                        TokenKind::RightParen => {}
                        _ => {
                            return Err(ParserError::UnexpectedToken(
                                self.token_buffer.token_value(token).to_string(),
                            ));
                        }
                    },
                    None => {
                        return Err(ParserError::UnexpectedToken(
                            "expected closing paren".to_string(),
                        ));
                    }
                }
            }
            TokenKind::Bang => {
                let r_bp = UnaryOp::Not.prefix_binding_power();
                self.expr_bp(r_bp)?;
                self.instructions.push(Instruction::UnaryOp(UnaryOp::Not));
            }
            TokenKind::Minus => {
                let r_bp = UnaryOp::Neg.prefix_binding_power();
                self.expr_bp(r_bp)?;
                self.instructions.push(Instruction::UnaryOp(UnaryOp::Neg));
            }
            _ => {
                return Err(ParserError::UnexpectedToken(
                    self.token_buffer.token_value(next_token).to_string(),
                ));
            }
        }

        while let Some(token) = self.peek() {
            let op = match self.token_buffer.token_kind(token) {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::BangEq => BinaryOp::Ne,
                TokenKind::Gte => BinaryOp::Gte,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Lte => BinaryOp::Lte,
                TokenKind::AndAnd => BinaryOp::And,
                TokenKind::OrOr => BinaryOp::Or,
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                TokenKind::Eq => BinaryOp::Assign,
                TokenKind::RightParen => break, // Closing paren
                _ => {
                    return Err(ParserError::UnexpectedToken(
                        self.token_buffer.token_value(token).to_string(),
                    ));
                }
            };

            let (l_bp, r_bp) = op.infix_binding_power();
            if l_bp < min_bp {
                break;
            }

            // Consume the operator token
            self.next();

            // Handle assignment specially
            if op == BinaryOp::Assign {
                // For assignment, the last instruction should be LoadReg
                // We need to replace it with StoreReg after parsing RHS
                if let Some(Instruction::LoadReg(reg)) = self.instructions.last().copied() {
                    // Remove the LoadReg instruction
                    self.instructions.pop();
                    // Parse RHS
                    self.expr_bp(r_bp)?;
                    // Emit StoreReg which stores the value and leaves it on stack
                    self.instructions.push(Instruction::StoreReg(reg));
                } else {
                    return Err(ParserError::UnexpectedToken(
                        "can only assign to registers".to_string(),
                    ));
                }
            } else {
                self.expr_bp(r_bp)?;
                self.instructions.push(Instruction::BinaryOp(op));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::assembler::lexer::Lexer;

    fn parse_test_instructions(input: &str) -> Vec<Instruction> {
        let token_buffer = Lexer::lex(input).unwrap();
        let tokens = token_buffer.tokens();
        Parser::parse(&token_buffer, tokens).unwrap()
    }

    fn eval_helper(input: &str) -> Result<i64, ArithmeticError> {
        let token_buffer = Lexer::lex(input).map_err(ArithmeticError::Parser)?;
        let tokens = token_buffer.tokens();
        ArithmeticEvaluator::evaluate(&token_buffer, tokens)
    }

    #[test]
    fn test_simple_trailing_token_example() {
        // Simple example showing that trailing tokens are now allowed
        let result = eval_helper("5 + 3");
        assert_eq!(result.unwrap(), 8);

        // Same expression with trailing closing paren - should also work now
        let result = eval_helper("5 + 3)");
        assert_eq!(result.unwrap(), 8);
    }

    #[test]
    fn single_token_parse_test() {
        let instructions = parse_test_instructions("1");
        assert_eq!(instructions, vec![Instruction::Push(1)]);
    }

    #[test]
    fn negation_parse_test() {
        let instructions = parse_test_instructions("-1");
        assert_eq!(
            instructions,
            vec![Instruction::Push(1), Instruction::UnaryOp(UnaryOp::Neg)]
        );
    }

    #[test]
    fn simple_parse_test() {
        let instructions = parse_test_instructions("1 + 2 * 3");
        // Should be: Push(1), Push(2), Push(3), Mul, Add
        assert_eq!(
            instructions,
            vec![
                Instruction::Push(1),
                Instruction::Push(2),
                Instruction::Push(3),
                Instruction::BinaryOp(BinaryOp::Mul),
                Instruction::BinaryOp(BinaryOp::Add),
            ]
        );
    }

    #[test]
    fn simple_paren() {
        let instructions = parse_test_instructions("( 0 )");
        assert_eq!(instructions, vec![Instruction::Push(0)]);
    }

    #[test]
    fn paren_parse_test() {
        let instructions = parse_test_instructions("1 + ( 2 * 3 )");
        // Should be: Push(1), Push(2), Push(3), Mul, Add
        assert_eq!(
            instructions,
            vec![
                Instruction::Push(1),
                Instruction::Push(2),
                Instruction::Push(3),
                Instruction::BinaryOp(BinaryOp::Mul),
                Instruction::BinaryOp(BinaryOp::Add),
            ]
        );
    }

    #[test]
    fn no_whitespace_test() {
        let instructions = parse_test_instructions("3+3");
        assert_eq!(
            instructions,
            vec![
                Instruction::Push(3),
                Instruction::Push(3),
                Instruction::BinaryOp(BinaryOp::Add),
            ]
        );
    }

    #[test]
    fn paren_no_whitespace_test() {
        let instructions = parse_test_instructions("(1*7)");
        assert_eq!(
            instructions,
            vec![
                Instruction::Push(1),
                Instruction::Push(7),
                Instruction::BinaryOp(BinaryOp::Mul),
            ]
        );
    }

    #[test]
    fn evaluator_basic_arithmetic() {
        assert_eq!(eval_helper("3+4").unwrap(), 7);
        assert_eq!(eval_helper("10-3").unwrap(), 7);
        assert_eq!(eval_helper("6*7").unwrap(), 42);
        assert_eq!(eval_helper("15/3").unwrap(), 5);
        assert_eq!(eval_helper("17%5").unwrap(), 2);
    }

    #[test]
    fn evaluator_precedence() {
        assert_eq!(eval_helper("2+3*4").unwrap(), 14);
        assert_eq!(eval_helper("20/4+1").unwrap(), 6);
        assert_eq!(eval_helper("2*3+4*5").unwrap(), 26);
    }

    #[test]
    fn evaluator_parentheses() {
        assert_eq!(eval_helper("(2+3)*4").unwrap(), 20);
        assert_eq!(eval_helper("2*(3+4)").unwrap(), 14);
        assert_eq!(eval_helper("((2+3)*4)").unwrap(), 20);
    }

    #[test]
    fn evaluator_comparisons() {
        assert_eq!(eval_helper("5>3").unwrap(), 1);
        assert_eq!(eval_helper("3>5").unwrap(), 0);
        assert_eq!(eval_helper("5>=5").unwrap(), 1);
        assert_eq!(eval_helper("3<=5").unwrap(), 1);
        assert_eq!(eval_helper("5==5").unwrap(), 1);
        assert_eq!(eval_helper("5!=3").unwrap(), 1);
    }

    #[test]
    fn evaluator_logical() {
        assert_eq!(eval_helper("1&&1").unwrap(), 1);
        assert_eq!(eval_helper("1&&0").unwrap(), 0);
        assert_eq!(eval_helper("0||1").unwrap(), 1);
        assert_eq!(eval_helper("0||0").unwrap(), 0);
    }

    #[test]
    fn evaluator_no_whitespace() {
        assert_eq!(eval_helper("3+4*5").unwrap(), 23);
        assert_eq!(eval_helper("(2+3)*4").unwrap(), 20);
        assert_eq!(eval_helper("10/2+3").unwrap(), 8);
    }

    #[test]
    fn evaluator_division_by_zero() {
        assert!(eval_helper("5/0").is_err());
        assert!(eval_helper("7%0").is_err());
    }

    #[test]
    fn evaluator_invalid_syntax() {
        assert!(eval_helper("3+").is_err());
        assert!(eval_helper("*5").is_err());
        assert!(eval_helper("(3+4").is_err());
        // Note: "3+4)" now succeeds (evaluates "3+4" and ignores the trailing ")")
    }

    #[test]
    fn evaluator_ignores_trailing_tokens() {
        // Test with trailing parentheses (these work because ) stops the expression parsing)
        assert_eq!(eval_helper("3+4)").unwrap(), 7);
        assert_eq!(eval_helper("2*3))").unwrap(), 6);
        assert_eq!(eval_helper("(5 + 3)))").unwrap(), 8);
    }

    // Original test suite cases
    #[test]
    fn original_test_1() {
        assert_eq!(eval_helper("1").unwrap(), 1);
    }

    #[test]
    fn original_test_2() {
        assert_eq!(eval_helper("2 == 2").unwrap(), 1);
    }

    #[test]
    fn original_test_3() {
        assert_eq!(eval_helper("0-2*2+11 == 7").unwrap(), 1);
    }

    #[test]
    fn original_test_4() {
        assert_eq!(eval_helper("2 + -1 == 1").unwrap(), 1);
    }

    #[test]
    fn original_test_5() {
        assert_eq!(eval_helper("2+(2+2*(2+2*3-1)-1) == 17").unwrap(), 1);
    }

    #[test]
    fn original_test_6() {
        assert_eq!(eval_helper("1 && 3 -2*1 - 1 || 1").unwrap(), 1);
    }

    #[test]
    fn original_test_7() {
        assert_eq!(eval_helper("!(1 && 3-2*1-1)").unwrap(), 1);
    }

    #[test]
    fn original_test_8() {
        assert_eq!(eval_helper("1 && 2 || 1").unwrap(), 1);
    }

    // Failure case tests
    #[test]
    fn test_overflow_addition() {
        let max_val = i64::MAX;
        let expr = format!("{} + 1", max_val);
        match eval_helper(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_underflow_addition() {
        // Use a value close to MIN but not exactly MIN to avoid lexer issues
        let near_min = i64::MIN + 1;
        let expr = format!("{} + (-2)", near_min);
        match eval_helper(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Underflow)) => {}
            other => panic!("Expected Underflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_overflow_subtraction() {
        let max_val = i64::MAX;
        let expr = format!("{} - (-1)", max_val);
        match eval_helper(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_underflow_subtraction() {
        // Use a value close to MIN but not exactly MIN to avoid lexer issues
        let near_min = i64::MIN + 1;
        let expr = format!("{} - 2", near_min);
        match eval_helper(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Underflow)) => {}
            other => panic!("Expected Underflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_overflow_multiplication() {
        let large_val = i64::MAX / 2;
        let expr = format!("{} * 3", large_val);
        match eval_helper(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_overflow_unary_negation() {
        // Test negating the minimum value that can cause overflow
        // i64::MIN is -9223372036854775808, but we can't parse that literal
        // So we construct it: -(9223372036854775807 + 1) and then negate that
        let expr = "-(-9223372036854775807 - 1)";
        match eval_helper(expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error for negating MIN, got {:?}", other),
        }
    }

    #[test]
    fn test_division_by_zero_literal() {
        match eval_helper("42 / 0") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!("Expected DivisionByZero error, got {:?}", other),
        }
    }

    #[test]
    fn test_modulo_by_zero() {
        match eval_helper("42 % 0") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!("Expected DivisionByZero error for modulo, got {:?}", other),
        }
    }

    #[test]
    fn test_division_by_zero_expression() {
        match eval_helper("10 / (5 - 5)") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!(
                "Expected DivisionByZero error from expression, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_mismatched_parens() {
        match eval_helper("(1 + 2") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for mismatched parens, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_unexpected_operator() {
        match eval_helper("+ 5") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for unexpected operator, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_trailing_operator() {
        match eval_helper("5 +") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for trailing operator, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_lexer_error_invalid_character() {
        match eval_helper("5 @ 3") {
            Err(ArithmeticError::Parser(ParserError::UnexpectedToken(_))) => {}
            other => panic!(
                "Expected Parser error for invalid character, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_lexer_error_incomplete_operator() {
        match eval_helper("5 & 3") {
            Err(ArithmeticError::Parser(ParserError::InvalidToken(_))) => {}
            other => panic!(
                "Expected Lexer error for incomplete operator, got {:?}",
                other
            ),
        }
    }

    // Register assignment tests
    #[test]
    fn test_basic_register_assignment() {
        assert_eq!(eval_helper("a=5").unwrap(), 5);
        assert_eq!(eval_helper("x=42").unwrap(), 42);
    }

    #[test]
    fn test_register_assignment_and_use() {
        assert_eq!(eval_helper("(a=2)*a").unwrap(), 4);
        assert_eq!(eval_helper("(b=3)+b").unwrap(), 6);
    }

    #[test]
    fn test_assignment_with_expression() {
        assert_eq!(eval_helper("a=2+3").unwrap(), 5);
        assert_eq!(eval_helper("(b=5*2)-b").unwrap(), 0);
    }

    #[test]
    fn test_right_associative_assignment() {
        assert_eq!(eval_helper("a=b=3").unwrap(), 3);
        assert_eq!(eval_helper("x=y=z=7").unwrap(), 7);
    }

    #[test]
    fn test_assignment_precedence() {
        assert_eq!(eval_helper("a=2+3").unwrap(), 5);
        assert_eq!(eval_helper("(a=2)+3").unwrap(), 5);
    }

    #[test]
    fn test_unbound_register_error() {
        match eval_helper("a+1") {
            Err(ArithmeticError::Evaluation(EvalError::UnboundRegister('a'))) => {}
            other => panic!("Expected UnboundRegister error for 'a', got {:?}", other),
        }
    }

    #[test]
    fn test_invalid_register_names() {
        // Uppercase letters should be rejected by parser
        match eval_helper("A=1") {
            Err(ArithmeticError::Parser(ParserError::UnexpectedToken(_))) => {}
            other => panic!(
                "Expected Parser error for uppercase register, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_assignment_to_non_register() {
        // Should fail at parse time - can't assign to literals
        match eval_helper("5=10") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for literal assignment, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn original_register_test() {
        // The original test case: (a = 2)*a == 4
        assert_eq!(eval_helper("(a=2)*a==4").unwrap(), 1);
    }
}
