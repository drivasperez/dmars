pub struct Cursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    len: usize,
    // keep line starts for later line/col mapping (optional during lex)
    pub line_starts: Vec<usize>,
}

impl<'a> Cursor<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            len: src.len(),
            line_starts: vec![0],
        }
    }

    #[inline]
    pub fn eof(&self) -> bool {
        self.pos >= self.len
    }

    #[inline]
    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos.min(self.len);
    }

    #[inline]
    pub fn peek(&self) -> Option<u8> {
        if self.eof() {
            None
        } else {
            Some(self.bytes[self.pos])
        }
    }

    #[inline]
    pub fn advance(&mut self, offset: usize) {
        self.pos = (self.pos + offset).min(self.len);
    }

    #[inline]
    pub fn peek_two(&self) -> Option<u8> {
        if self.pos >= self.len - 1 {
            None
        } else {
            Some(self.bytes[self.pos + 1])
        }
    }

    #[inline]
    pub fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }
    #[inline]
    pub fn slice(&self, start: usize, end: usize) -> &'a str {
        // start/end must be on char boundaries; we maintain that invariant.
        &self.src[start..end]
    }

    #[inline]
    pub fn bump_char(&mut self) -> Option<()> {
        let b = self.peek()?;
        let w = utf8_len(b);
        self.pos = (self.pos + w).min(self.len);
        Some(())
    }

    #[inline]
    pub fn pos(&self) -> usize {
        self.pos
    }

    #[inline]
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// Advance cursor to the next newline or EOF, returning whether a newline was found
    pub fn advance_to_newline_or_eof(&mut self) -> bool {
        self.advance_to_byte2(b'\n', b'\r').is_some()
    }

    pub fn distance_to_byte(&mut self, needle: u8) -> Option<usize> {
        memchr::memchr(needle, &self.bytes[self.pos..])
    }

    pub fn distance_to_byte2(&mut self, needle1: u8, needle2: u8) -> Option<usize> {
        memchr::memchr2(needle1, needle2, &self.bytes[self.pos..])
    }

    pub fn distance_to_byte3(&mut self, needle1: u8, needle2: u8, needle3: u8) -> Option<usize> {
        memchr::memchr3(needle1, needle2, needle3, &self.bytes[self.pos..])
    }

    /// Advance cursor to the next occurrence of needle byte or EOF
    /// Returns true if needle found, false if EOF reached
    pub fn advance_to_byte(&mut self, needle: u8) -> bool {
        if let Some(offset) = self.distance_to_byte(needle) {
            self.pos += offset;
            true
        } else {
            // No needle found, advance to EOF
            self.pos = self.len;
            false
        }
    }

    /// Advance cursor to the next occurrence of needle1 or needle2, or EOF
    /// Returns Some(byte) for which needle was found, None for EOF
    pub fn advance_to_byte2(&mut self, needle1: u8, needle2: u8) -> Option<u8> {
        if let Some(offset) = self.distance_to_byte2(needle1, needle2) {
            self.pos += offset;
            Some(self.bytes[self.pos])
        } else {
            // No needle found, advance to EOF
            self.pos = self.len;
            None
        }
    }

    /// Advance cursor to the next occurrence of needle1, needle2, or needle3, or EOF
    /// Returns Some(byte) for which needle was found, None for EOF
    pub fn advance_to_byte3(&mut self, needle1: u8, needle2: u8, needle3: u8) -> Option<u8> {
        if let Some(offset) = self.distance_to_byte3(needle1, needle2, needle3) {
            self.pos += offset;
            Some(self.bytes[self.pos])
        } else {
            // No needle found, advance to EOF
            self.pos = self.len;
            None
        }
    }
}

#[inline]
fn utf8_len(first: u8) -> usize {
    // SAFETY: caller ensures `first` is either ASCII or the first byte of a UTF-8 seq.
    match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1, // treat invalid as 1 to avoid panic; you can validate if you prefer
    }
}
