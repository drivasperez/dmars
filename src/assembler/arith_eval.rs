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
//! use d_mars::ArithmeticEvaluator;
//!
//! // Basic arithmetic
//! assert_eq!(ArithmeticEvaluator::evaluate("2 + 3 * 4").unwrap(), 14);
//! assert_eq!(ArithmeticEvaluator::evaluate("(2 + 3) * 4").unwrap(), 20);
//!
//! // Comparisons and logical operations
//! assert_eq!(ArithmeticEvaluator::evaluate("5 > 3").unwrap(), 1);
//! assert_eq!(ArithmeticEvaluator::evaluate("1 && 0").unwrap(), 0);
//! assert_eq!(ArithmeticEvaluator::evaluate("!0").unwrap(), 1);
//!
//! // Register variables
//! assert_eq!(ArithmeticEvaluator::evaluate("(a=2)*a").unwrap(), 4);
//! assert_eq!(ArithmeticEvaluator::evaluate("a=b=5").unwrap(), 5);
//! ```
//!
//! ## Error Handling
//! The evaluator will return errors when it encounters:
//! - **Parse errors**: Invalid syntax, unexpected tokens, mismatched parentheses
//! - **Evaluation errors**: Division by zero, integer overflow/underflow, unbound registers
//! - **Lexer errors**: Invalid characters or incomplete operators

use std::fmt;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum EvalError {
    #[error("Integer overflow")]
    Overflow,
    #[error("Integer underflow")]
    Underflow,
    #[error("Division by zero")]
    DivisionByZero,
    #[error("Invalid operator usage")]
    InvalidOperator,
    #[error("Unbound register: '{0}'")]
    UnboundRegister(char),
}

#[derive(Debug, Error, Clone)]
pub enum ParserError {
    #[error("Unexpected token: {0:?}")]
    UnexpectedToken(String),
    #[error("Invalid token: '{0}'")]
    InvalidToken(String),
}

#[derive(Debug, Error)]
pub enum ArithmeticError {
    #[error("Parser error: {0}")]
    Parser(#[from] ParserError),
    #[error("Evaluation error: {0}")]
    Evaluation(#[from] EvalError),
}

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
/// use d_mars::ArithmeticEvaluator;
///
/// assert_eq!(ArithmeticEvaluator::evaluate("2 + 3").unwrap(), 5);
/// assert_eq!(ArithmeticEvaluator::evaluate("10 / 2").unwrap(), 5);
/// assert_eq!(ArithmeticEvaluator::evaluate("2 * 3 + 4").unwrap(), 10);
/// ```
///
/// Expressions with parentheses:
/// ```
/// # use d_mars::ArithmeticEvaluator;
/// assert_eq!(ArithmeticEvaluator::evaluate("(2 + 3) * 4").unwrap(), 20);
/// assert_eq!(ArithmeticEvaluator::evaluate("2 * (3 + 4)").unwrap(), 14);
/// ```
///
/// Comparison and logical operations:
/// ```
/// # use d_mars::ArithmeticEvaluator;
/// assert_eq!(ArithmeticEvaluator::evaluate("5 > 3").unwrap(), 1);
/// assert_eq!(ArithmeticEvaluator::evaluate("2 == 2").unwrap(), 1);
/// assert_eq!(ArithmeticEvaluator::evaluate("1 && 0").unwrap(), 0);
/// assert_eq!(ArithmeticEvaluator::evaluate("!0").unwrap(), 1);
/// ```
///
/// Register variables and assignment:
/// ```
/// # use d_mars::ArithmeticEvaluator;
/// assert_eq!(ArithmeticEvaluator::evaluate("a = 5").unwrap(), 5);
/// assert_eq!(ArithmeticEvaluator::evaluate("(a=2)*a").unwrap(), 4);
/// assert_eq!(ArithmeticEvaluator::evaluate("a=b=c=7").unwrap(), 7);
/// ```
///
/// # Errors
///
/// Returns `ArithmeticError` for various error conditions:
///
/// ```should_panic
/// # use d_mars::ArithmeticEvaluator;
/// // Division by zero
/// ArithmeticEvaluator::evaluate("5 / 0").unwrap();
/// ```
///
/// ```should_panic
/// # use d_mars::ArithmeticEvaluator;
/// // Unbound register
/// ArithmeticEvaluator::evaluate("a + 1").unwrap();
/// ```
///
/// ```should_panic
/// # use d_mars::ArithmeticEvaluator;
/// // Invalid syntax
/// ArithmeticEvaluator::evaluate("2 +").unwrap();
/// ```
pub struct ArithmeticEvaluator;

impl ArithmeticEvaluator {
    /// Evaluates an arithmetic expression from a string.
    ///
    /// Parses the input string as an arithmetic expression and evaluates it, returning
    /// the result as an `i64` value. Each call creates a fresh register context.
    ///
    /// # Arguments
    ///
    /// * `input` - A string slice containing the arithmetic expression to evaluate
    ///
    /// # Returns
    ///
    /// * `Ok(i64)` - The evaluated result of the expression
    /// * `Err(ArithmeticError)` - Error information if parsing or evaluation fails
    ///
    /// # Examples
    ///
    /// ```
    /// use d_mars::ArithmeticEvaluator;
    ///
    /// // Simple arithmetic
    /// assert_eq!(ArithmeticEvaluator::evaluate("3 + 4").unwrap(), 7);
    ///
    /// // With operator precedence
    /// assert_eq!(ArithmeticEvaluator::evaluate("2 + 3 * 4").unwrap(), 14);
    ///
    /// // With register assignment
    /// assert_eq!(ArithmeticEvaluator::evaluate("(x=10) / 2").unwrap(), 5);
    /// ```
    pub fn evaluate(input: &str) -> Result<i64, ArithmeticError> {
        let instructions = Parser::parse(input)?;
        let mut registers = Registers::new();
        let result = execute_instructions(&instructions, &mut registers)?;
        Ok(result)
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Neg, // Unary minus
    Not, // Unary NOT
}

fn left_assoc(p: u8) -> (u8, u8) {
    (p, p + 1)
}

fn right_assoc(p: u8) -> (u8, u8) {
    (p + 1, p)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    BinaryOperator(BinaryOp),
    UnaryOperator(UnaryOp),
    Literal(i64),
    Register(char),
    OpenParen,
    CloseParen,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::BinaryOperator(op) => write!(f, "{}", op),
            Token::UnaryOperator(op) => write!(f, "{}", op),
            Token::Literal(value) => write!(f, "{}", value),
            Token::Register(name) => write!(f, "{}", name),
            Token::OpenParen => write!(f, "("),
            Token::CloseParen => write!(f, ")"),
        }
    }
}

// Lookup table for single-character tokens
const SINGLE_CHAR_TOKENS: [Option<Token>; 256] = {
    let mut table = [None; 256];

    // Arithmetic operators
    table[b'+' as usize] = Some(Token::BinaryOperator(BinaryOp::Add));
    table[b'-' as usize] = Some(Token::BinaryOperator(BinaryOp::Sub));
    table[b'*' as usize] = Some(Token::BinaryOperator(BinaryOp::Mul));
    table[b'/' as usize] = Some(Token::BinaryOperator(BinaryOp::Div));
    table[b'%' as usize] = Some(Token::BinaryOperator(BinaryOp::Mod));

    // Parentheses
    table[b'(' as usize] = Some(Token::OpenParen);
    table[b')' as usize] = Some(Token::CloseParen);

    // Note: registers and multi-char operators handled separately
    table
};

struct Tokens<'input> {
    bytes: &'input [u8],
    position: usize,
}

impl<'input> Tokens<'input> {
    pub fn new(input: &'input str) -> Self {
        Tokens {
            bytes: input.as_bytes(),
            position: 0,
        }
    }

    fn peek_char(&self) -> Result<Option<char>, ParserError> {
        match self.bytes.get(self.position) {
            Some(&byte) => {
                if byte.is_ascii() {
                    Ok(Some(byte as char))
                } else {
                    Err(ParserError::InvalidToken(format!(
                        "Non-ASCII character at position {}",
                        self.position
                    )))
                }
            }
            None => Ok(None), // End of input
        }
    }

    fn next_char(&mut self) -> Result<Option<char>, ParserError> {
        match self.bytes.get(self.position) {
            Some(&byte) => {
                if byte.is_ascii() {
                    self.position += 1;
                    Ok(Some(byte as char))
                } else {
                    Err(ParserError::InvalidToken(format!(
                        "Non-ASCII character at position {}",
                        self.position
                    )))
                }
            }
            None => Ok(None), // End of input
        }
    }

    // Direct integer parsing without string allocation
    #[inline]
    fn parse_integer(&mut self, first_digit: u8) -> Result<i64, ParserError> {
        let mut result = (first_digit - b'0') as i64;

        // Parse remaining digits directly
        loop {
            match self.bytes.get(self.position) {
                Some(&byte) if byte.is_ascii_digit() => {
                    // Check for overflow before multiplication
                    if result > (i64::MAX - (byte - b'0') as i64) / 10 {
                        return Err(ParserError::InvalidToken("integer overflow".to_string()));
                    }

                    result = result * 10 + (byte - b'0') as i64;
                    self.position += 1;
                }
                Some(&byte) if byte.is_ascii() => {
                    // Non-digit ASCII character, we're done
                    break;
                }
                Some(_) => {
                    // Non-ASCII character
                    return Err(ParserError::InvalidToken(format!(
                        "Non-ASCII character at position {}",
                        self.position
                    )));
                }
                None => {
                    // End of input
                    break;
                }
            }
        }

        Ok(result)
    }

    // State machine for parsing multi-character operators
    fn parse_multi_char_operator(&mut self, first_char: char) -> Result<Token, ParserError> {
        match first_char {
            '&' => {
                match self.peek_char()? {
                    Some('&') => {
                        self.next_char()?; // consume second '&'
                        Ok(Token::BinaryOperator(BinaryOp::And))
                    }
                    _ => Err(ParserError::InvalidToken("&".to_string())),
                }
            }
            '|' => {
                match self.peek_char()? {
                    Some('|') => {
                        self.next_char()?; // consume second '|'
                        Ok(Token::BinaryOperator(BinaryOp::Or))
                    }
                    _ => Err(ParserError::InvalidToken("|".to_string())),
                }
            }
            '=' => {
                match self.peek_char()? {
                    Some('=') => {
                        self.next_char()?; // consume second '='
                        Ok(Token::BinaryOperator(BinaryOp::Eq))
                    }
                    _ => Ok(Token::BinaryOperator(BinaryOp::Assign)),
                }
            }
            '!' => {
                match self.peek_char()? {
                    Some('=') => {
                        self.next_char()?; // consume '='
                        Ok(Token::BinaryOperator(BinaryOp::Ne))
                    }
                    _ => Ok(Token::UnaryOperator(UnaryOp::Not)),
                }
            }
            '>' => {
                match self.peek_char()? {
                    Some('=') => {
                        self.next_char()?; // consume '='
                        Ok(Token::BinaryOperator(BinaryOp::Gte))
                    }
                    _ => Ok(Token::BinaryOperator(BinaryOp::Gt)),
                }
            }
            '<' => {
                match self.peek_char()? {
                    Some('=') => {
                        self.next_char()?; // consume '='
                        Ok(Token::BinaryOperator(BinaryOp::Lte))
                    }
                    _ => Ok(Token::BinaryOperator(BinaryOp::Lt)),
                }
            }
            _ => unreachable!("parse_multi_char_operator called with invalid character"),
        }
    }
}

impl<'input> Iterator for Tokens<'input> {
    type Item = Result<Token, ParserError>;

    fn next(&mut self) -> Option<Self::Item> {
        // Skip whitespace (ASCII only)
        loop {
            match self.peek_char() {
                Ok(Some(ch)) if matches!(ch, ' ' | '\t' | '\n' | '\r') => {
                    if let Err(e) = self.next_char() {
                        return Some(Err(e));
                    }
                    continue;
                }
                Ok(Some(_)) => break,          // Found non-whitespace
                Ok(None) => return None,       // End of input
                Err(e) => return Some(Err(e)), // Non-ASCII error
            }
        }

        match self.next_char() {
            Ok(Some(ch)) => {
                let byte = ch as u8;

                // Fast lookup for single-character tokens
                if let Some(token) = SINGLE_CHAR_TOKENS[byte as usize] {
                    return Some(Ok(token));
                }

                // Handle remaining cases
                match ch {
                    '&' | '|' | '=' | '!' | '>' | '<' => match self.parse_multi_char_operator(ch) {
                        Ok(token) => Some(Ok(token)),
                        Err(e) => Some(Err(e)),
                    },
                    ch @ 'a'..='z' => Some(Ok(Token::Register(ch))),
                    '0'..='9' => {
                        // Parse integer directly without string allocation
                        match self.parse_integer(byte) {
                            Ok(num) => Some(Ok(Token::Literal(num))),
                            Err(e) => Some(Err(e)),
                        }
                    }
                    ch => Some(Err(ParserError::InvalidToken(ch.to_string()))),
                }
            }
            Ok(None) => None,       // End of input
            Err(e) => Some(Err(e)), // Non-ASCII error
        }
    }
}

struct Parser<'input> {
    tokens: std::iter::Peekable<Tokens<'input>>,
    instructions: Vec<Instruction>,
}

impl<'input> Parser<'input> {
    pub fn new(input: &'input str) -> Self {
        // Pre-allocate instructions vec based on rough estimate of input length
        let estimated_instructions = input.len() / 2;
        Parser {
            tokens: Tokens::new(input).peekable(),
            instructions: Vec::with_capacity(estimated_instructions),
        }
    }

    pub fn parse(input: &'input str) -> Result<Vec<Instruction>, ParserError> {
        let mut parser = Parser::new(input);
        parser.expr_bp(0)?;

        // Check if there are any remaining tokens
        match parser.tokens.peek() {
            None => Ok(parser.instructions), // End of input - all tokens consumed
            Some(Ok(_)) => Err(ParserError::UnexpectedToken(
                "unexpected token after expression".to_string(),
            )),
            Some(Err(e)) => Err(e.clone()),
        }
    }

    fn expr_bp(&mut self, min_bp: u8) -> Result<(), ParserError> {
        let next_token = match self.tokens.next() {
            Some(Ok(token)) => token,
            Some(Err(e)) => return Err(e),
            None => {
                return Err(ParserError::UnexpectedToken(
                    "unexpected end of input".to_string(),
                ));
            }
        };

        // Emit instruction for the left-hand side (primary expression)
        match next_token {
            Token::Literal(val) => {
                self.instructions.push(Instruction::Push(val));
            }
            Token::Register(c) => {
                self.instructions.push(Instruction::LoadReg(c));
            }
            Token::OpenParen => {
                self.expr_bp(0)?;
                match self.tokens.next() {
                    Some(Ok(Token::CloseParen)) => {}
                    Some(Ok(token)) => return Err(ParserError::UnexpectedToken(token.to_string())),
                    Some(Err(e)) => return Err(e),
                    None => {
                        return Err(ParserError::UnexpectedToken(
                            "expected closing paren".to_string(),
                        ));
                    }
                }
            }
            Token::UnaryOperator(op) => {
                let r_bp = op.prefix_binding_power();
                self.expr_bp(r_bp)?;
                self.instructions.push(Instruction::UnaryOp(op));
            }
            Token::BinaryOperator(BinaryOp::Sub) => {
                // Handle unary minus (when - appears as prefix)
                let r_bp = UnaryOp::Neg.prefix_binding_power();
                self.expr_bp(r_bp)?;
                self.instructions.push(Instruction::UnaryOp(UnaryOp::Neg));
            }
            token => return Err(ParserError::UnexpectedToken(token.to_string())),
        }

        loop {
            let op = match self.tokens.peek() {
                Some(Ok(Token::BinaryOperator(op))) => *op,
                Some(Ok(Token::CloseParen)) | None => break, // End of input or closing paren
                Some(Ok(token)) => return Err(ParserError::UnexpectedToken(token.to_string())),
                Some(Err(e)) => return Err(e.clone()),
            };

            let (l_bp, r_bp) = op.infix_binding_power();
            if l_bp < min_bp {
                break;
            }

            // Consume the operator token
            self.tokens.next();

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

    fn parse_test_instructions(input: &str) -> Vec<Instruction> {
        Parser::parse(input).unwrap()
    }

    #[test]
    fn single_token_parse_test() {
        let instructions = parse_test_instructions("1");
        assert_eq!(instructions, vec![Instruction::Push(1)]);
    }

    #[test]
    fn negation_parse_test() {
        let instructions = parse_test_instructions("-1");
        assert_eq!(instructions, vec![Instruction::Push(-1)]);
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
        assert_eq!(ArithmeticEvaluator::evaluate("3+4").unwrap(), 7);
        assert_eq!(ArithmeticEvaluator::evaluate("10-3").unwrap(), 7);
        assert_eq!(ArithmeticEvaluator::evaluate("6*7").unwrap(), 42);
        assert_eq!(ArithmeticEvaluator::evaluate("15/3").unwrap(), 5);
        assert_eq!(ArithmeticEvaluator::evaluate("17%5").unwrap(), 2);
    }

    #[test]
    fn evaluator_precedence() {
        assert_eq!(ArithmeticEvaluator::evaluate("2+3*4").unwrap(), 14);
        assert_eq!(ArithmeticEvaluator::evaluate("20/4+1").unwrap(), 6);
        assert_eq!(ArithmeticEvaluator::evaluate("2*3+4*5").unwrap(), 26);
    }

    #[test]
    fn evaluator_parentheses() {
        assert_eq!(ArithmeticEvaluator::evaluate("(2+3)*4").unwrap(), 20);
        assert_eq!(ArithmeticEvaluator::evaluate("2*(3+4)").unwrap(), 14);
        assert_eq!(ArithmeticEvaluator::evaluate("((2+3)*4)").unwrap(), 20);
    }

    #[test]
    fn evaluator_comparisons() {
        assert_eq!(ArithmeticEvaluator::evaluate("5>3").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("3>5").unwrap(), 0);
        assert_eq!(ArithmeticEvaluator::evaluate("5>=5").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("3<=5").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("5==5").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("5!=3").unwrap(), 1);
    }

    #[test]
    fn evaluator_logical() {
        assert_eq!(ArithmeticEvaluator::evaluate("1&&1").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("1&&0").unwrap(), 0);
        assert_eq!(ArithmeticEvaluator::evaluate("0||1").unwrap(), 1);
        assert_eq!(ArithmeticEvaluator::evaluate("0||0").unwrap(), 0);
    }

    #[test]
    fn evaluator_no_whitespace() {
        assert_eq!(ArithmeticEvaluator::evaluate("3+4*5").unwrap(), 23);
        assert_eq!(ArithmeticEvaluator::evaluate("(2+3)*4").unwrap(), 20);
        assert_eq!(ArithmeticEvaluator::evaluate("10/2+3").unwrap(), 8);
    }

    #[test]
    fn evaluator_division_by_zero() {
        assert!(ArithmeticEvaluator::evaluate("5/0").is_err());
        assert!(ArithmeticEvaluator::evaluate("7%0").is_err());
    }

    #[test]
    fn evaluator_invalid_syntax() {
        assert!(ArithmeticEvaluator::evaluate("3+").is_err());
        assert!(ArithmeticEvaluator::evaluate("*5").is_err());
        assert!(ArithmeticEvaluator::evaluate("(3+4").is_err());
        assert!(ArithmeticEvaluator::evaluate("3+4)").is_err());
    }

    // Original test suite cases
    #[test]
    fn original_test_1() {
        assert_eq!(ArithmeticEvaluator::evaluate("1").unwrap(), 1);
    }

    #[test]
    fn original_test_2() {
        assert_eq!(ArithmeticEvaluator::evaluate("2 == 2").unwrap(), 1);
    }

    #[test]
    fn original_test_3() {
        assert_eq!(ArithmeticEvaluator::evaluate("0-2*2+11 == 7").unwrap(), 1);
    }

    #[test]
    fn original_test_4() {
        assert_eq!(ArithmeticEvaluator::evaluate("2 + -1 == 1").unwrap(), 1);
    }

    #[test]
    fn original_test_5() {
        assert_eq!(
            ArithmeticEvaluator::evaluate("2+(2+2*(2+2*3-1)-1) == 17").unwrap(),
            1
        );
    }

    #[test]
    fn original_test_6() {
        assert_eq!(
            ArithmeticEvaluator::evaluate("1 && 3 -2*1 - 1 || 1").unwrap(),
            1
        );
    }

    #[test]
    fn original_test_7() {
        assert_eq!(ArithmeticEvaluator::evaluate("!(1 && 3-2*1-1)").unwrap(), 1);
    }

    #[test]
    fn original_test_8() {
        assert_eq!(ArithmeticEvaluator::evaluate("1 && 2 || 1").unwrap(), 1);
    }

    // Failure case tests
    #[test]
    fn test_overflow_addition() {
        let max_val = i64::MAX;
        let expr = format!("{} + 1", max_val);
        match ArithmeticEvaluator::evaluate(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_underflow_addition() {
        // Use a value close to MIN but not exactly MIN to avoid lexer issues
        let near_min = i64::MIN + 1;
        let expr = format!("{} + (-2)", near_min);
        match ArithmeticEvaluator::evaluate(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Underflow)) => {}
            other => panic!("Expected Underflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_overflow_subtraction() {
        let max_val = i64::MAX;
        let expr = format!("{} - (-1)", max_val);
        match ArithmeticEvaluator::evaluate(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_underflow_subtraction() {
        // Use a value close to MIN but not exactly MIN to avoid lexer issues
        let near_min = i64::MIN + 1;
        let expr = format!("{} - 2", near_min);
        match ArithmeticEvaluator::evaluate(&expr) {
            Err(ArithmeticError::Evaluation(EvalError::Underflow)) => {}
            other => panic!("Expected Underflow error, got {:?}", other),
        }
    }

    #[test]
    fn test_overflow_multiplication() {
        let large_val = i64::MAX / 2;
        let expr = format!("{} * 3", large_val);
        match ArithmeticEvaluator::evaluate(&expr) {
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
        match ArithmeticEvaluator::evaluate(expr) {
            Err(ArithmeticError::Evaluation(EvalError::Overflow)) => {}
            other => panic!("Expected Overflow error for negating MIN, got {:?}", other),
        }
    }

    #[test]
    fn test_division_by_zero_literal() {
        match ArithmeticEvaluator::evaluate("42 / 0") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!("Expected DivisionByZero error, got {:?}", other),
        }
    }

    #[test]
    fn test_modulo_by_zero() {
        match ArithmeticEvaluator::evaluate("42 % 0") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!("Expected DivisionByZero error for modulo, got {:?}", other),
        }
    }

    #[test]
    fn test_division_by_zero_expression() {
        match ArithmeticEvaluator::evaluate("10 / (5 - 5)") {
            Err(ArithmeticError::Evaluation(EvalError::DivisionByZero)) => {}
            other => panic!(
                "Expected DivisionByZero error from expression, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_mismatched_parens() {
        match ArithmeticEvaluator::evaluate("(1 + 2") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for mismatched parens, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_unexpected_operator() {
        match ArithmeticEvaluator::evaluate("+ 5") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for unexpected operator, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_parser_error_trailing_operator() {
        match ArithmeticEvaluator::evaluate("5 +") {
            Err(ArithmeticError::Parser(_)) => {}
            other => panic!(
                "Expected Parser error for trailing operator, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_lexer_error_invalid_character() {
        match ArithmeticEvaluator::evaluate("5 @ 3") {
            Err(ArithmeticError::Parser(ParserError::InvalidToken(_))) => {}
            other => panic!(
                "Expected Lexer error for invalid character, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_lexer_error_incomplete_operator() {
        match ArithmeticEvaluator::evaluate("5 & 3") {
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
        assert_eq!(ArithmeticEvaluator::evaluate("a=5").unwrap(), 5);
        assert_eq!(ArithmeticEvaluator::evaluate("x=42").unwrap(), 42);
    }

    #[test]
    fn test_register_assignment_and_use() {
        assert_eq!(ArithmeticEvaluator::evaluate("(a=2)*a").unwrap(), 4);
        assert_eq!(ArithmeticEvaluator::evaluate("(b=3)+b").unwrap(), 6);
    }

    #[test]
    fn test_assignment_with_expression() {
        assert_eq!(ArithmeticEvaluator::evaluate("a=2+3").unwrap(), 5);
        assert_eq!(ArithmeticEvaluator::evaluate("(b=5*2)-b").unwrap(), 0);
    }

    #[test]
    fn test_right_associative_assignment() {
        assert_eq!(ArithmeticEvaluator::evaluate("a=b=3").unwrap(), 3);
        assert_eq!(ArithmeticEvaluator::evaluate("x=y=z=7").unwrap(), 7);
    }

    #[test]
    fn test_assignment_precedence() {
        assert_eq!(ArithmeticEvaluator::evaluate("a=2+3").unwrap(), 5);
        assert_eq!(ArithmeticEvaluator::evaluate("(a=2)+3").unwrap(), 5);
    }

    #[test]
    fn test_unbound_register_error() {
        match ArithmeticEvaluator::evaluate("a+1") {
            Err(ArithmeticError::Evaluation(EvalError::UnboundRegister('a'))) => {}
            other => panic!("Expected UnboundRegister error for 'a', got {:?}", other),
        }
    }

    #[test]
    fn test_invalid_register_names() {
        // Uppercase letters should be rejected by lexer
        match ArithmeticEvaluator::evaluate("A=1") {
            Err(ArithmeticError::Parser(ParserError::InvalidToken(_))) => {}
            other => panic!(
                "Expected Lexer error for uppercase register, got {:?}",
                other
            ),
        }
    }

    #[test]
    fn test_assignment_to_non_register() {
        // Should fail at parse time - can't assign to literals
        match ArithmeticEvaluator::evaluate("5=10") {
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
        assert_eq!(ArithmeticEvaluator::evaluate("(a=2)*a==4").unwrap(), 1);
    }
}
