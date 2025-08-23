use thiserror::Error;

use crate::assembler::lexer::Token;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warrior {
    pub name: Option<String>,
    pub date: Option<String>,
    pub author: Option<String>,
    pub instructions: Vec<Instruction>,
}

#[derive(Debug, Clone, Hash, Copy, PartialEq, Eq)]
pub enum Opcode {
    Add,
    Cmp,
    Dat,
    Div,
    Djn,
    Jmp,
    Jmz,
    Jmn,
    Mod,
    Mov,
    Mul,
    Sub,
    Spl,
    Slt,
    Seq,
    Sne,
    Nop,
    Ldp,
    Stp,
}

impl Opcode {
    pub fn from_token_value(value: &str) -> Self {
        match value {
            code if code.eq_ignore_ascii_case("DAT") => Opcode::Dat,
            code if code.eq_ignore_ascii_case("MOV") => Opcode::Mov,
            code if code.eq_ignore_ascii_case("ADD") => Opcode::Add,
            code if code.eq_ignore_ascii_case("SUB") => Opcode::Sub,
            code if code.eq_ignore_ascii_case("CMP") => Opcode::Cmp,
            code if code.eq_ignore_ascii_case("JMP") => Opcode::Jmp,
            code if code.eq_ignore_ascii_case("JMZ") => Opcode::Jmz,
            code if code.eq_ignore_ascii_case("JMN") => Opcode::Jmn,
            code if code.eq_ignore_ascii_case("DJN") => Opcode::Djn,
            code if code.eq_ignore_ascii_case("SPL") => Opcode::Spl,
            code if code.eq_ignore_ascii_case("SLT") => Opcode::Slt,
            code if code.eq_ignore_ascii_case("MUL") => Opcode::Mul,
            code if code.eq_ignore_ascii_case("DIV") => Opcode::Div,
            code if code.eq_ignore_ascii_case("MOD") => Opcode::Mod,
            code if code.eq_ignore_ascii_case("SEQ") => Opcode::Seq,
            code if code.eq_ignore_ascii_case("SNE") => Opcode::Sne,
            code if code.eq_ignore_ascii_case("NOP") => Opcode::Nop,
            code if code.eq_ignore_ascii_case("LDP") => Opcode::Ldp,
            code if code.eq_ignore_ascii_case("STP") => Opcode::Stp,
            _ => panic!("Invalid instruction format"),
        }
    }
}

impl std::fmt::Display for Opcode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Opcode::Dat => write!(f, "DAT"),
            Opcode::Mov => write!(f, "MOV"),
            Opcode::Add => write!(f, "ADD"),
            Opcode::Sub => write!(f, "SUB"),
            Opcode::Cmp => write!(f, "CMP"),
            Opcode::Jmp => write!(f, "JMP"),
            Opcode::Jmz => write!(f, "JMZ"),
            Opcode::Jmn => write!(f, "JMN"),
            Opcode::Djn => write!(f, "DJN"),
            Opcode::Spl => write!(f, "SPL"),
            Opcode::Slt => write!(f, "SLT"),
            Opcode::Mul => write!(f, "MUL"),
            Opcode::Div => write!(f, "DIV"),
            Opcode::Mod => write!(f, "MOD"),
            Opcode::Seq => write!(f, "SEQ"),
            Opcode::Sne => write!(f, "SNE"),
            Opcode::Nop => write!(f, "NOP"),
            Opcode::Ldp => write!(f, "LDP"),
            Opcode::Stp => write!(f, "STP"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressMode {
    Immediate,         //                               #
    Direct,            // $
    IndirectB,         // @
    PreDecrIndirectB,  // <
    PostIncrIndirectB, // >
    IndirectA,         // *
    PreDecrIndirectA,  // {
    PostIncrIndirectA, // }
}

impl std::fmt::Display for AddressMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AddressMode::Immediate => write!(f, "#"),
            AddressMode::Direct => write!(f, "$"),
            AddressMode::IndirectB => write!(f, "@"),
            AddressMode::PreDecrIndirectB => write!(f, "<"),
            AddressMode::PostIncrIndirectB => write!(f, ">"),
            AddressMode::IndirectA => write!(f, "*"),
            AddressMode::PreDecrIndirectA => write!(f, "{{"),
            AddressMode::PostIncrIndirectA => write!(f, "}}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modifier {
    A,
    B,
    AB,
    BA,
    F,
    X,
    I,
}

impl std::fmt::Display for Modifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Modifier::A => write!(f, "A"),
            Modifier::B => write!(f, "B"),
            Modifier::AB => write!(f, "AB"),
            Modifier::BA => write!(f, "BA"),
            Modifier::F => write!(f, "F"),
            Modifier::X => write!(f, "X"),
            Modifier::I => write!(f, "I"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub opcode: Opcode,
    pub modifier: Option<Modifier>,
    pub a_mode: AddressMode,
    pub a_value: i32,
    pub b_mode: AddressMode,
    pub b_value: i32,
}

impl std::fmt::Display for Instruction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.modifier {
            Some(modifier) => write!(
                f,
                "{}.{} {}{} {}{}",
                self.opcode, modifier, self.a_mode, self.a_value, self.b_mode, self.b_value
            ),
            None => write!(
                f,
                "{} {}{} {}{}",
                self.opcode, self.a_mode, self.a_value, self.b_mode, self.b_value
            ),
        }
    }
}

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
