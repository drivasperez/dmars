use crate::assembler::types::Opcode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Opcode(Opcode),
    Comment,
    Identifier,
    Comma,
    Dot,
    Number,
    Hash,
    Dollar,
    At,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    BangEq,
    Lt,
    Gt,
    Lte,
    Gte,
    Bang,
    AndAnd,
    OrOr,
    LeftParen,
    RightParen,
}

/// Flyweight token struct
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    idx: u32,
}

/// Guestimate how many tokens this code will produce.
fn guess_buffer_size(source: &str) -> usize {
    source.len()
}

#[derive(Default)]
pub struct TokenBuffer<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    /// Type of each token.
    types: Vec<TokenKind>,
    /// Offset into the source code.
    offsets: Vec<u32>,
    /// Length of each token.
    lengths: Vec<u32>,
}

impl<'a> TokenBuffer<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self {
            source,
            tokens: Vec::with_capacity(guess_buffer_size(source)),
            types: Vec::with_capacity(guess_buffer_size(source)),
            offsets: Vec::with_capacity(guess_buffer_size(source)),
            lengths: Vec::with_capacity(guess_buffer_size(source)),
        }
    }

    pub fn source(&self) -> &'a str {
        self.source
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    pub fn push(&mut self, token_type: TokenKind, offset: u32, length: u32) -> Token {
        self.types.push(token_type);
        self.offsets.push(offset);
        self.lengths.push(length);

        let idx = self.tokens.len() as u32;
        let token = Token { idx };
        self.tokens.push(token);

        token
    }

    pub fn token_offset(&self, tok: Token) -> u32 {
        self.offsets[tok.idx as usize]
    }

    pub fn token_length(&self, tok: Token) -> u32 {
        self.lengths[tok.idx as usize]
    }

    pub fn token_kind(&self, tok: Token) -> TokenKind {
        self.types[tok.idx as usize]
    }

    pub fn token_value(&self, tok: Token) -> &str {
        let offset = self.token_offset(tok) as usize;
        let length = self.token_length(tok) as usize;
        &self.source[offset..offset + length]
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    pub fn show_token(&self, tok: Token) -> &'a str {
        let offset = self.token_offset(tok) as usize;
        let length = self.token_length(tok) as usize;
        &self.source[offset..offset + length]
    }
}
