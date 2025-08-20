use crate::assembler::{
    lexer::{Token, TokenKind},
    types::{Opcode, ParserError},
};

use super::{LexResult, Lexer};

type ByteHandler = fn(&mut Lexer) -> LexResult<Token>;

#[rustfmt::skip]
/// Lookup table mapping any incoming byte to a handler function defined below.
pub(super) static BYTE_HANDLERS: [ByteHandler; 256] = [
//   0    1    2    3    4    5    6    7    8    9    A    B    C    D    E    F   //
    ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, // 0
    ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, // 1
    ERR, EXL, QOT, HSH, DOL, PRC, AMP, QOT, PNO, PNC, ATR, PLS, COM, MIN, PRD, SLH, // 2
    ZER, DIG, DIG, DIG, DIG, DIG, DIG, DIG, DIG, DIG, COL, SEM, LSS, EQL, MOR, QST, // 3
    AT_, U_A, U_B, U_C, U_D, U_E, U_F, U_G, U_H, U_I, U_J, U_K, U_L, U_M, U_N, U_O, // 4
    U_P, U_Q, U_R, U_S, U_T, U_U, U_V, U_W, U_X, U_Y, U_Z, BTO, IDN, BTC, CRT, IDN, // 5
    TPL, L_A, L_B, L_C, L_D, L_E, L_F, L_G, L_H, L_I, L_J, L_K, L_L, L_M, L_N, L_O, // 6
    L_P, L_Q, L_R, L_S, L_T, L_U, L_V, L_W, L_X, L_Y, L_Z, BEO, PIP, BEC, TLD, ERR, // 7
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // 8
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // 9
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // A
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // B
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // C
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // D
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // E
    UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, UNI, // F
];

const ERR: ByteHandler = |lex| {
    let c = lex.peek().unwrap();
    Err(ParserError::InvalidByte(c))
};

const UNX: ByteHandler = |lex| {
    let c = &lex.tokens.source()[lex.start..]
        .chars()
        .next()
        .expect("We just encountered a character");

    Err(ParserError::InvalidToken(c.to_string()))
};

const UNI: ByteHandler = UNX;
const BEO: ByteHandler = UNX;
const PIP: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'|') {
        Ok(lex.add_token(TokenKind::OrOr, lex.start as u32, 2))
    } else {
        Err(ParserError::InvalidToken("|".to_string())) // Single | not valid
    }
};
const BEC: ByteHandler = UNX;
const TLD: ByteHandler = UNX;

macro_rules! single_byte_handler {
    ($name:ident, $token_type:ident) => {
        const $name: ByteHandler =
            |lex| Ok(lex.add_token(super::TokenKind::$token_type, lex.start as u32, 1));
    };
}

single_byte_handler!(COM, Comma);
single_byte_handler!(PRD, Dot);
single_byte_handler!(HSH, Hash);
single_byte_handler!(DOL, Dollar);
single_byte_handler!(AT_, At);
single_byte_handler!(PLS, Plus);
single_byte_handler!(MIN, Minus);
single_byte_handler!(ATR, Star);
single_byte_handler!(SLH, Slash);
single_byte_handler!(PRC, Percent);
const EQL: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'=') {
        Ok(lex.add_token(TokenKind::EqEq, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::Eq, lex.start as u32, 1))
    }
};
const LSS: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'=') {
        Ok(lex.add_token(TokenKind::Lte, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::Lt, lex.start as u32, 1))
    }
};
const MOR: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'=') {
        Ok(lex.add_token(TokenKind::Gte, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::Gt, lex.start as u32, 1))
    }
};
const EXL: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'=') {
        Ok(lex.add_token(TokenKind::BangEq, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::Bang, lex.start as u32, 1))
    }
};
single_byte_handler!(PNO, LeftParen);
single_byte_handler!(PNC, RightParen);
const SEM: ByteHandler = |lex| lex.add_comment();

macro_rules! keyword_handler {
    ($name:ident, $(($keyword:literal, $token_kind:expr)),*) => {
        const $name: ByteHandler = |lex| {
            lex.add_keyword(&|s| match s {
                $(s if s.eq_ignore_ascii_case($keyword) => Some($token_kind),)*
                _ => None,
            })
        };
    };
}

// Placeholder handlers for missing jump table entries
const QOT: ByteHandler = UNX;
const AMP: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'&') {
        Ok(lex.add_token(TokenKind::AndAnd, lex.start as u32, 2))
    } else {
        Err(ParserError::InvalidToken("&".to_string())) // Single & not valid
    }
};
const ZER: ByteHandler = |lex| lex.add_number();
const DIG: ByteHandler = |lex| lex.add_number();
const COL: ByteHandler = UNX;
const QST: ByteHandler = UNX;
const IDN: ByteHandler = |lex| lex.add_identifier();
const BTO: ByteHandler = UNX;
const BTC: ByteHandler = UNX;
const CRT: ByteHandler = UNX;
const TPL: ByteHandler = UNX;
keyword_handler!(L_A, ("ADD", TokenKind::Opcode(Opcode::Add)));
keyword_handler!(U_A, ("ADD", TokenKind::Opcode(Opcode::Add)));
const L_B: ByteHandler = IDN;
const U_B: ByteHandler = IDN;
keyword_handler!(L_C, ("CMP", TokenKind::Opcode(Opcode::Cmp)));
keyword_handler!(U_C, ("CMP", TokenKind::Opcode(Opcode::Cmp)));
keyword_handler!(
    L_D,
    ("DAT", TokenKind::Opcode(Opcode::Dat)),
    ("DIV", TokenKind::Opcode(Opcode::Div)),
    ("DJN", TokenKind::Opcode(Opcode::Djn))
);
keyword_handler!(
    U_D,
    ("DAT", TokenKind::Opcode(Opcode::Dat)),
    ("DIV", TokenKind::Opcode(Opcode::Div)),
    ("DJN", TokenKind::Opcode(Opcode::Djn))
);
const L_E: ByteHandler = IDN;
const U_E: ByteHandler = IDN;
const L_F: ByteHandler = IDN;
const U_F: ByteHandler = IDN;
const L_G: ByteHandler = IDN;
const U_G: ByteHandler = IDN;
const L_H: ByteHandler = IDN;
const U_H: ByteHandler = IDN;
const L_I: ByteHandler = IDN;
const U_I: ByteHandler = IDN;
keyword_handler!(
    L_J,
    ("JMP", TokenKind::Opcode(Opcode::Jmp)),
    ("JMZ", TokenKind::Opcode(Opcode::Jmz)),
    ("JMN", TokenKind::Opcode(Opcode::Jmn))
);
keyword_handler!(
    U_J,
    ("JMP", TokenKind::Opcode(Opcode::Jmp)),
    ("JMZ", TokenKind::Opcode(Opcode::Jmz)),
    ("JMN", TokenKind::Opcode(Opcode::Jmn))
);
const L_K: ByteHandler = IDN;
const U_K: ByteHandler = IDN;
keyword_handler!(L_L, ("LDP", TokenKind::Opcode(Opcode::Ldp)));
keyword_handler!(U_L, ("LDP", TokenKind::Opcode(Opcode::Ldp)));
keyword_handler!(
    L_M,
    ("MOD", TokenKind::Opcode(Opcode::Mod)),
    ("MOV", TokenKind::Opcode(Opcode::Mov)),
    ("MUL", TokenKind::Opcode(Opcode::Mul))
);
keyword_handler!(
    U_M,
    ("MOD", TokenKind::Opcode(Opcode::Mod)),
    ("MOV", TokenKind::Opcode(Opcode::Mov)),
    ("MUL", TokenKind::Opcode(Opcode::Mul))
);
keyword_handler!(L_N, ("NOP", TokenKind::Opcode(Opcode::Nop)));
keyword_handler!(U_N, ("NOP", TokenKind::Opcode(Opcode::Nop)));
const L_O: ByteHandler = IDN;
const U_O: ByteHandler = IDN;
const L_P: ByteHandler = IDN;
const U_P: ByteHandler = IDN;
const L_Q: ByteHandler = IDN;
const U_Q: ByteHandler = IDN;
const L_R: ByteHandler = IDN;
const U_R: ByteHandler = IDN;
keyword_handler!(
    L_S,
    ("SUB", TokenKind::Opcode(Opcode::Sub)),
    ("SPL", TokenKind::Opcode(Opcode::Spl)),
    ("SEQ", TokenKind::Opcode(Opcode::Seq)),
    ("SNE", TokenKind::Opcode(Opcode::Sne)),
    ("STP", TokenKind::Opcode(Opcode::Stp))
);
keyword_handler!(
    U_S,
    ("SUB", TokenKind::Opcode(Opcode::Sub)),
    ("SPL", TokenKind::Opcode(Opcode::Spl)),
    ("SEQ", TokenKind::Opcode(Opcode::Seq)),
    ("SNE", TokenKind::Opcode(Opcode::Sne)),
    ("STP", TokenKind::Opcode(Opcode::Stp))
);
const L_T: ByteHandler = IDN;
const U_T: ByteHandler = IDN;
const L_U: ByteHandler = IDN;
const U_U: ByteHandler = IDN;
const L_V: ByteHandler = IDN;
const U_V: ByteHandler = IDN;
const L_W: ByteHandler = IDN;
const U_W: ByteHandler = IDN;
const L_X: ByteHandler = IDN;
const U_X: ByteHandler = IDN;
const L_Y: ByteHandler = IDN;
const U_Y: ByteHandler = IDN;
const L_Z: ByteHandler = IDN;
const U_Z: ByteHandler = IDN;
