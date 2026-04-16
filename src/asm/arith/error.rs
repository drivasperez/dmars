use crate::asm::arith::lexer::Token;
use thiserror::Error;

#[derive(Debug, PartialEq, Eq, Error, Clone)]
pub enum ParserError {
    #[error("Unexpected token: {0:?}")]
    UnexpectedToken(Token),
    #[error("Can only assign to registers")]
    InvalidAssignmentTarget,
    #[error("Invalid token: '{0}'")]
    InvalidToken(String),
    #[error("Invalid byte: '{0}'")]
    InvalidByte(u8),
    #[error("Unexpected end of file")]
    UnexpectedEof,
    #[error("Invalid instruction format")]
    InvalidInstructionFormat,
}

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

#[derive(Debug, Error)]
pub enum ArithmeticError {
    #[error("Parser error: {0}")]
    Parser(#[from] ParserError),
    #[error("Evaluation error: {0}")]
    Evaluation(#[from] EvalError),
}
