use crate::assembler::{
    lexer::{Token, TokenKind},
    types::ParserError,
};

use super::{LexResult, Lexer};

type ByteHandler = fn(&mut Lexer) -> LexResult<Token>;

#[rustfmt::skip]
/// Lookup table mapping any incoming byte to a handler function defined below.
pub(super) static BYTE_HANDLERS: [ByteHandler; 256] = [
//   0    1    2    3    4    5    6    7    8    9    A    B    C    D    E    F   //
    ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, NEW, ERR, ERR, NEW, ERR, ERR, // 0
    ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, ERR, // 1
    ERR, EXL, QOT, HSH, DOL, PRC, AMP, QOT, PNO, PNC, ATR, PLS, COM, MIN, PRD, SLH, // 2
    ZER, DIG, DIG, DIG, DIG, DIG, DIG, DIG, DIG, DIG, COL, SEM, LSS, EQL, MOR, QST, // 3
    AT_, U_A, U_B, U_C, U_D, U_E, U_F, U_G, U_H, U_I, U_J, U_K, U_L, U_M, U_N, U_O, // 4
    U_P, U_Q, U_R, U_S, U_T, U_U, U_V, U_W, U_X, U_Y, U_Z, LSQ, IDN, RSQ, CRT, IDN, // 5
    TPL, L_A, L_B, L_C, L_D, L_E, L_F, L_G, L_H, L_I, L_J, L_K, L_L, L_M, L_N, L_O, // 6
    L_P, L_Q, L_R, L_S, L_T, L_U, L_V, L_W, L_X, L_Y, L_Z, LCU, PIP, RCU, TLD, ERR, // 7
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
const PIP: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'|') {
        Ok(lex.add_token(TokenKind::OrOr, lex.start as u32, 2))
    } else {
        Err(ParserError::InvalidToken("|".to_string())) // Single | not valid
    }
};
const TLD: ByteHandler = UNX;

macro_rules! single_byte_handler {
    ($name:ident, $token_type:ident) => {
        const $name: ByteHandler =
            |lex| Ok(lex.add_token(super::TokenKind::$token_type, lex.start as u32, 1));
    };
}

single_byte_handler!(COM, Comma);

const PRD: ByteHandler = |lex| lex.add_modifier();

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
        Ok(lex.add_token(TokenKind::LeftAngleEq, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::LeftAngle, lex.start as u32, 1))
    }
};
const MOR: ByteHandler = |lex| {
    if lex.peek_next() == Some(b'=') {
        Ok(lex.add_token(TokenKind::RightAngleEq, lex.start as u32, 2))
    } else {
        Ok(lex.add_token(TokenKind::RightAngle, lex.start as u32, 1))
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
single_byte_handler!(LSQ, LeftSquare);
single_byte_handler!(RSQ, RightSquare);
single_byte_handler!(LCU, LeftCurly);
single_byte_handler!(RCU, RightCurly);
const SEM: ByteHandler = |lex| lex.add_comment_or_assert();
const NEW: ByteHandler = |lex| lex.add_newline();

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
        Ok(lex.add_token(TokenKind::Ampersand, lex.start as u32, 1))
    }
};
const ZER: ByteHandler = |lex| lex.add_number();
const DIG: ByteHandler = |lex| lex.add_number();
const COL: ByteHandler = UNX;
const QST: ByteHandler = UNX;
const IDN: ByteHandler = |lex| lex.add_identifier();
const CRT: ByteHandler = UNX;
const TPL: ByteHandler = UNX;
keyword_handler!(L_A, ("ADD", TokenKind::Opcode));
keyword_handler!(U_A, ("ADD", TokenKind::Opcode));
const L_B: ByteHandler = IDN;
const U_B: ByteHandler = IDN;
keyword_handler!(L_C, ("CMP", TokenKind::Opcode));
keyword_handler!(U_C, ("CMP", TokenKind::Opcode));
keyword_handler!(
    L_D,
    ("DAT", TokenKind::Opcode),
    ("DIV", TokenKind::Opcode),
    ("DJN", TokenKind::Opcode)
);
keyword_handler!(
    U_D,
    ("DAT", TokenKind::Opcode),
    ("DIV", TokenKind::Opcode),
    ("DJN", TokenKind::Opcode)
);
keyword_handler!(L_E, ("END", TokenKind::End), ("EQU", TokenKind::Equ));
keyword_handler!(U_E, ("END", TokenKind::End), ("EQU", TokenKind::Equ));
const L_F: ByteHandler = |lex| {
    if lex.check_word_at_position("for") {
        lex.add_for_block()
    } else {
        lex.add_identifier()
    }
};
const U_F: ByteHandler = |lex| {
    if lex.check_word_at_position("FOR") {
        lex.add_for_block()
    } else {
        lex.add_identifier()
    }
};
const L_G: ByteHandler = IDN;
const U_G: ByteHandler = IDN;
const L_H: ByteHandler = IDN;
const U_H: ByteHandler = IDN;
const L_I: ByteHandler = IDN;
const U_I: ByteHandler = IDN;
keyword_handler!(
    L_J,
    ("JMP", TokenKind::Opcode),
    ("JMZ", TokenKind::Opcode),
    ("JMN", TokenKind::Opcode)
);
keyword_handler!(
    U_J,
    ("JMP", TokenKind::Opcode),
    ("JMZ", TokenKind::Opcode),
    ("JMN", TokenKind::Opcode)
);
const L_K: ByteHandler = IDN;
const U_K: ByteHandler = IDN;
keyword_handler!(L_L, ("LDP", TokenKind::Opcode));
keyword_handler!(U_L, ("LDP", TokenKind::Opcode));
keyword_handler!(
    L_M,
    ("MOD", TokenKind::Opcode),
    ("MOV", TokenKind::Opcode),
    ("MUL", TokenKind::Opcode)
);
keyword_handler!(
    U_M,
    ("MOD", TokenKind::Opcode),
    ("MOV", TokenKind::Opcode),
    ("MUL", TokenKind::Opcode)
);
keyword_handler!(L_N, ("NOP", TokenKind::Opcode));
keyword_handler!(U_N, ("NOP", TokenKind::Opcode));
keyword_handler!(L_O, ("ORG", TokenKind::Org));
keyword_handler!(U_O, ("ORG", TokenKind::Org));
const L_P: ByteHandler = IDN;
const U_P: ByteHandler = IDN;
const L_Q: ByteHandler = IDN;
const U_Q: ByteHandler = IDN;
keyword_handler!(L_R, ("ROF", TokenKind::Rof));
keyword_handler!(U_R, ("ORG", TokenKind::Rof));
keyword_handler!(
    L_S,
    ("SUB", TokenKind::Opcode),
    ("SPL", TokenKind::Opcode),
    ("SLT", TokenKind::Opcode),
    ("SEQ", TokenKind::Opcode),
    ("SNE", TokenKind::Opcode),
    ("STP", TokenKind::Opcode)
);
keyword_handler!(
    U_S,
    ("SUB", TokenKind::Opcode),
    ("SPL", TokenKind::Opcode),
    ("SLT", TokenKind::Opcode),
    ("SEQ", TokenKind::Opcode),
    ("SNE", TokenKind::Opcode),
    ("STP", TokenKind::Opcode)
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
