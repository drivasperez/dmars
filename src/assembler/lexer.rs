use super::types::Opcode;
use logos::Logos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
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
pub enum UnaryOp {
    Neg, // Unary minus
    Not, // Unary NOT
}

#[derive(Debug, Clone, PartialEq, Eq, Logos)]
pub enum Token<'s> {
    #[token("DAT", |_| Opcode::Dat, ignore(ascii_case))]
    #[token("MOV", |_| Opcode::Mov, ignore(ascii_case))]
    #[token("ADD", |_| Opcode::Add, ignore(ascii_case))]
    #[token("SUB", |_| Opcode::Sub, ignore(ascii_case))]
    #[token("CMP", |_| Opcode::Cmp, ignore(ascii_case))]
    #[token("JMP", |_| Opcode::Jmp, ignore(ascii_case))]
    #[token("JMZ", |_| Opcode::Jmz, ignore(ascii_case))]
    #[token("JMN", |_| Opcode::Jmn, ignore(ascii_case))]
    #[token("DJN", |_| Opcode::Djn, ignore(ascii_case))]
    #[token("SPL", |_| Opcode::Spl, ignore(ascii_case))]
    #[token("MUL", |_| Opcode::Mul, ignore(ascii_case))]
    #[token("DIV", |_| Opcode::Div, ignore(ascii_case))]
    #[token("MOD", |_| Opcode::Mod, ignore(ascii_case))]
    #[token("SEQ", |_| Opcode::Seq, ignore(ascii_case))]
    #[token("SNE", |_| Opcode::Sne, ignore(ascii_case))]
    #[token("NOP", |_| Opcode::Nop, ignore(ascii_case))]
    #[token("LDP", |_| Opcode::Ldp, ignore(ascii_case))]
    #[token("STP", |_| Opcode::Stp, ignore(ascii_case))]
    Opcode(Opcode),
    #[regex(r"[A-Za-z_][A-Za-z0-9_]*")]
    Identifier(&'s str),

    #[token(";")]
    Comment,

    #[token(",")]
    Comma,

    #[token(".")]
    Dot,

    #[regex(r"-?[0-9]+", |lex| lex.slice().parse().unwrap_or(0))]
    Number(i32),

    #[token("#")]
    Hash,
    #[token("$")]
    Dollar,
    #[token("@")]
    At,

    // Numeric Expressions
    #[token("+")]
    Plus,
    #[token("-")]
    Minus,
    #[token("*")]
    Star,
    #[token("/")]
    Slash,
    #[token("%")]
    Percent,
    #[token("==")]
    EqEq,
    #[token("!=")]
    Ne,
    #[token("<")]
    Lt,
    #[token(">")]
    Gt,
    #[token("<=")]
    Lte,
    #[token(">=")]
    Gte,
    #[token("!")]
    Bang,
    #[token("(")]
    LeftParen,
    #[token(")")]
    RightParen,
}
