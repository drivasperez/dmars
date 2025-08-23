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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    pub offset: u32,
    pub length: u32,
}

impl Token {
    pub fn value<'s>(&self, source: &'s str) -> &'s str {
        &source[self.offset as usize..self.offset as usize + self.length as usize]
    }

    pub fn offset(&self) -> usize {
        self.offset as usize
    }

    pub fn length(&self) -> usize {
        self.length as usize
    }

    pub fn kind(&self) -> TokenKind {
        self.kind
    }

    pub fn span(&self) -> (usize, usize) {
        let start = self.offset();
        let end = start + self.length();
        (start, end)
    }

    pub fn line_info(&self, source: &str) -> LineInfo {
        let offset = self.offset as usize;
        let mut line = 1;
        let mut column = 1;

        for (i, byte) in source.bytes().enumerate() {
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

/// Guestimate how many tokens this code will produce.
fn guess_buffer_size(source: &str) -> usize {
    source.len()
}
