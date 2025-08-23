#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineInfo {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Opcode,
    Comment,
    Identifier,
    Comma,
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
    LeftAngle,
    RightAngle,
    LeftAngleEq,
    RightAngleEq,
    Bang,
    Ampersand,
    AndAnd,
    OrOr,
    LeftParen,
    RightParen,
    LeftSquare,
    RightSquare,
    LeftCurly,
    RightCurly,

    // Modifiers
    DotA,
    DotB,
    DotAB,
    DotBA,
    DotF,
    DotX,
    DotI,

    // Non-opcode keywords
    End,
    Equ,
    For,
    Org,
    Rof,
    Assert,

    // Statement separator
    Newline,
}


/// Flyweight token struct
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    idx: u32,
}

impl Token {
    pub fn value<'a>(&self, buffer: &'a TokenBuf<'a>) -> &'a str {
        buffer.token_value(*self)
    }

    pub fn kind(&self, buffer: &TokenBuf<'_>) -> TokenKind {
        buffer.token_kind(*self)
    }

    pub fn span(&self, buffer: &TokenBuf<'_>) -> (usize, usize) {
        let start = buffer.offsets[self.idx as usize];
        let end = start + buffer.lengths[self.idx as usize];
        (start as usize, end as usize)
    }

    pub fn line_info(&self, buffer: &TokenBuf<'_>) -> LineInfo {
        buffer.line_info(*self)
    }
}

/// Guestimate how many tokens this code will produce.
fn guess_buffer_size(source: &str) -> usize {
    source.len()
}

#[derive(Default, Debug)]
pub struct TokenBuf<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    /// Type of each token.
    types: Vec<TokenKind>,
    /// Offset into the source code.
    offsets: Vec<u32>,
    /// Length of each token.
    lengths: Vec<u32>,
}

impl<'a> TokenBuf<'a> {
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

    pub fn token(&self, idx: usize) -> Option<Token> {
        self.tokens.get(idx).cloned()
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

    pub fn token_offset(&self, token: Token) -> u32 {
        self.offsets[token.idx as usize]
    }

    pub fn token_length(&self, token: Token) -> u32 {
        self.lengths[token.idx as usize]
    }

    pub fn token_kind(&self, token: Token) -> TokenKind {
        self.types[token.idx as usize]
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

    pub fn line_info(&self, token: Token) -> LineInfo {
        let offset = self.token_offset(token) as usize;
        let mut line = 1;
        let mut column = 1;

        for (i, byte) in self.source.bytes().enumerate() {
            if i >= offset {
                break;
            }
            if byte == b'\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }

        LineInfo { line, column }
    }
}
