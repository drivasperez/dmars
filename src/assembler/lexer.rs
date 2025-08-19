use super::types::{Opcode, ParserError};
use logos::Logos;

pub type Lexer<'input> = logos::Lexer<'input, Token<'input>>;
impl ParserError {
    fn from_lexer(lex: &mut Lexer<'_>) -> Self {
        Self::InvalidToken(lex.slice().chars().next().unwrap().to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Logos)]
#[logos(skip r"[ \t\n\f]+", error(ParserError, ParserError::from_lexer))] // Skip whitespace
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

    #[regex(r"[0-9]+", |lex| lex.slice().parse().unwrap_or(0))]
    Number(i64),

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
    #[token("=")]
    Eq,
    #[token("==")]
    EqEq,
    #[token("!=")]
    BangEq,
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
    #[token("&&")]
    AndAnd,
    #[token("||")]
    OrOr,

    #[token("(")]
    LeftParen,
    #[token(")")]
    RightParen,
}

impl std::fmt::Display for Token<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Token::Identifier(id) => write!(f, "{}", id),
            Token::Number(n) => write!(f, "{}", n),
            Token::Plus => write!(f, "+"),
            Token::Minus => write!(f, "-"),
            Token::Star => write!(f, "*"),
            Token::Slash => write!(f, "/"),
            Token::Percent => write!(f, "%"),
            Token::Eq => write!(f, "="),
            Token::EqEq => write!(f, "=="),
            Token::BangEq => write!(f, "!="),
            Token::Lt => write!(f, "<"),
            Token::Gt => write!(f, ">"),
            Token::Lte => write!(f, "<="),
            Token::Gte => write!(f, ">="),
            Token::Bang => write!(f, "!"),
            Token::LeftParen => write!(f, "("),
            Token::RightParen => write!(f, ")"),
            Token::At => write!(f, "@"),
            Token::Hash => write!(f, "#"),
            Token::Dollar => write!(f, "$"),
            Token::Dot => write!(f, "."),
            Token::Comma => write!(f, ","),
            Token::Comment => write!(f, ";"),
            Token::AndAnd => write!(f, "&&"),
            Token::OrOr => write!(f, "||"),
            Token::Opcode(opcode) => write!(f, "{}", opcode),
        }
    }
}
