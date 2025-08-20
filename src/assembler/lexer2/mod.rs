use crate::assembler::types::{Opcode, ParserError};
mod jump_table;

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

#[derive(Default)]
pub struct TokenBuffer {
    tokens: Vec<Token>,
    /// Type of each token.
    types: Vec<TokenKind>,
    /// Offset into the source code.
    offsets: Vec<u32>,
    /// Length of each token.
    lengths: Vec<u32>,
}

impl TokenBuffer {
    pub fn new() -> Self {
        Self {
            tokens: Vec::new(),
            types: Vec::new(),
            offsets: Vec::new(),
            lengths: Vec::new(),
        }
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

    pub fn token_type(&self, tok: Token) -> TokenKind {
        self.types[tok.idx as usize]
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn show_token<'a>(&self, tok: Token, input: &'a str) -> &'a str {
        let offset = self.token_offset(tok) as usize;
        let length = self.token_length(tok) as usize;
        &input[offset..offset + length]
    }
}

pub struct Lexer<'s> {
    pub input: &'s str,
    pub tokens: TokenBuffer,
    pub start: usize,
}

type LexResult<T> = Result<T, ParserError>;

impl<'s> Lexer<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            input: source,
            tokens: TokenBuffer::new(),
            start: 0,
        }
    }

    pub fn lex(source: &str) -> LexResult<TokenBuffer> {
        let mut lexer = Lexer::new(source);
        lexer.lex_source()
    }

    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.start).copied()
    }

    fn peek_next(&self) -> Option<u8> {
        self.input.as_bytes().get(self.start + 1).copied()
    }

    fn next(&mut self) -> Option<u8> {
        self.start += 1;
        self.input.as_bytes().get(self.start).copied()
    }

    fn add_token(&mut self, token_type: TokenKind, offset: u32, length: u32) -> Token {
        self.start += length as usize;
        self.tokens.push(token_type, offset, length)
    }

    fn scan_identifier(&self) -> LexResult<(usize, &str)> {
        let bytes = &self.input.as_bytes()[self.start..];
        let mut end = 0;

        // Fast ASCII identifier scanning
        for &byte in bytes {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => end += 1,
                0x80.. => {
                    // Non-ASCII in keyword position is an error
                    let c = self.input[self.start..].chars().next().unwrap();
                    return Err(ParserError::InvalidToken(c.to_string()));
                }
                _ => break, // Whitespace or other delimiter
            }
        }

        let keyword = &self.input[self.start..self.start + end];
        Ok((end, keyword))
    }

    fn add_keyword(&mut self, convert: &dyn Fn(&str) -> Option<TokenKind>) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let (length, keyword) = self.scan_identifier()?;

        let token_type = convert(keyword).unwrap_or(TokenKind::Identifier);
        Ok(self.add_token(token_type, start_offset, length as u32))
    }

    fn add_identifier(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let (length, _) = self.scan_identifier()?;

        Ok(self.add_token(TokenKind::Identifier, start_offset, length as u32))
    }

    fn add_number(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let bytes = &self.input.as_bytes()[self.start..];
        let mut length = 0;
        
        // Fast ASCII digit scanning
        for &byte in bytes {
            match byte {
                b'0'..=b'9' => length += 1,
                _ => break, // Non-digit, stop scanning
            }
        }
        
        // Ensure we scanned at least one digit
        if length == 0 {
            return Err(ParserError::InvalidToken("Expected digit".to_string()));
        }
        
        Ok(self.add_token(TokenKind::Number, start_offset, length as u32))
    }

    fn add_comment(&mut self) -> LexResult<Token> {
        // Skip the semicolon
        self.start += 1;
        
        let start_offset = self.start as u32;
        let bytes = self.input.as_bytes();
        let mut length = 0;
        
        // Scan until end of line (but don't include newline in token)
        while (self.start + length) < bytes.len() {
            match bytes[self.start + length] {
                b'\n' | b'\r' => break, // End of line
                _ => length += 1,
            }
        }
        
        // Create the token with the comment content (excluding semicolon and newlines)
        let token = self.add_token(TokenKind::Comment, start_offset, length as u32);
        
        // Now consume any newline characters (but don't include them in the token)
        let mut pos = self.start;
        if pos < bytes.len() && bytes[pos] == b'\r' {
            pos += 1; // Skip \r
        }
        if pos < bytes.len() && bytes[pos] == b'\n' {
            pos += 1; // Skip \n
        }
        self.start = pos;
        
        Ok(token)
    }

    fn skip_whitespace(&mut self) {
        let bytes = self.input.as_bytes();
        while self.start < bytes.len() {
            match bytes[self.start] {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0c => self.start += 1, // 0x0c is form feed
                _ => break,
            }
        }
    }

    fn lex_source(&mut self) -> LexResult<TokenBuffer> {
        while self.start < self.input.len() {
            // Skip any whitespace
            self.skip_whitespace();
            
            // Check if we've reached end of input
            if self.start >= self.input.len() {
                break;
            }
            
            // Use jump table to handle the current byte
            let byte = self.input.as_bytes()[self.start];
            let handler = jump_table::BYTE_HANDLERS[byte as usize];
            let _token = handler(self)?;
        }
        
        Ok(std::mem::take(&mut self.tokens))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_byte_tokens() {
        let tokens = Lexer::lex(",.$#@+-*/%=<>!()").expect("Lexing should succeed");
        assert_eq!(tokens.len(), 16);
        
        let expected = [
            TokenKind::Comma, TokenKind::Dot, TokenKind::Dollar, TokenKind::Hash, 
            TokenKind::At, TokenKind::Plus, TokenKind::Minus, TokenKind::Star,
            TokenKind::Slash, TokenKind::Percent, TokenKind::Eq, TokenKind::Lt,
            TokenKind::Gt, TokenKind::Bang, TokenKind::LeftParen, TokenKind::RightParen
        ];
        
        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_type(token), expected_kind);
        }
    }

    #[test]
    fn test_numbers() {
        let tokens = Lexer::lex("0 123 456").unwrap();
        assert_eq!(tokens.len(), 3);
        
        for i in 0..3 {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_type(token), TokenKind::Number);
        }
        
        // Check token content
        assert_eq!(tokens.show_token(tokens.tokens()[0], "0 123 456"), "0");
        assert_eq!(tokens.show_token(tokens.tokens()[1], "0 123 456"), "123");
        assert_eq!(tokens.show_token(tokens.tokens()[2], "0 123 456"), "456");
    }

    #[test]
    fn test_opcodes() {
        let tokens = Lexer::lex("MOV ADD mov add").unwrap();
        assert_eq!(tokens.len(), 4);
        
        for i in 0..4 {
            let token = tokens.tokens()[i];
            let token_type = tokens.token_type(token);
            match token_type {
                TokenKind::Opcode(Opcode::Mov) => assert!(i == 0 || i == 2),
                TokenKind::Opcode(Opcode::Add) => assert!(i == 1 || i == 3),
                _ => panic!("Expected opcode token"),
            }
        }
    }

    #[test]
    fn test_identifiers() {
        let tokens = Lexer::lex("variable loop1 _test").unwrap();
        assert_eq!(tokens.len(), 3);
        
        for i in 0..3 {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_type(token), TokenKind::Identifier);
        }
        
        assert_eq!(tokens.show_token(tokens.tokens()[0], "variable loop1 _test"), "variable");
        assert_eq!(tokens.show_token(tokens.tokens()[1], "variable loop1 _test"), "loop1");
        assert_eq!(tokens.show_token(tokens.tokens()[2], "variable loop1 _test"), "_test");
    }

    #[test]
    fn test_comments() {
        let tokens = Lexer::lex("; This is a comment\nMOV").unwrap();
        assert_eq!(tokens.len(), 2);
        
        let comment_token = tokens.tokens()[0];
        let mov_token = tokens.tokens()[1];
        
        assert_eq!(tokens.token_type(comment_token), TokenKind::Comment);
        assert_eq!(tokens.token_type(mov_token), TokenKind::Opcode(Opcode::Mov));
        
        assert_eq!(tokens.show_token(comment_token, "; This is a comment\nMOV"), " This is a comment");
    }

    #[test]
    fn test_comment_windows_newline() {
        let tokens = Lexer::lex("; Windows comment\r\nADD").unwrap();
        assert_eq!(tokens.len(), 2);
        
        let comment_token = tokens.tokens()[0];
        assert_eq!(tokens.token_type(comment_token), TokenKind::Comment);
        assert_eq!(tokens.show_token(comment_token, "; Windows comment\r\nADD"), " Windows comment");
    }

    #[test]
    fn test_whitespace_handling() {
        let tokens = Lexer::lex("  MOV\t123\n  ADD  ").unwrap();
        assert_eq!(tokens.len(), 3);
        
        assert_eq!(tokens.token_type(tokens.tokens()[0]), TokenKind::Opcode(Opcode::Mov));
        assert_eq!(tokens.token_type(tokens.tokens()[1]), TokenKind::Number);
        assert_eq!(tokens.token_type(tokens.tokens()[2]), TokenKind::Opcode(Opcode::Add));
    }

    #[test]
    fn test_mixed_assembly() {
        let tokens = Lexer::lex("MOV $1, @variable ; Copy constant to variable").unwrap();
        assert_eq!(tokens.len(), 7);
        
        let expected_types = [
            TokenKind::Opcode(Opcode::Mov),
            TokenKind::Dollar,
            TokenKind::Number,
            TokenKind::Comma,
            TokenKind::At,
            TokenKind::Identifier,
            TokenKind::Comment,
        ];
        
        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_type(tokens.tokens()[i]), expected);
        }
    }

    #[test]
    fn test_multi_character_tokens() {
        let tokens = Lexer::lex("== != <= >= && ||").unwrap();
        assert_eq!(tokens.len(), 6);
        
        let expected_types = [
            TokenKind::EqEq,
            TokenKind::BangEq,
            TokenKind::Lte,
            TokenKind::Gte,
            TokenKind::AndAnd,
            TokenKind::OrOr,
        ];
        
        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_type(tokens.tokens()[i]), expected);
        }
        
        // Check token content
        let input = "== != <= >= && ||";
        assert_eq!(tokens.show_token(tokens.tokens()[0], input), "==");
        assert_eq!(tokens.show_token(tokens.tokens()[1], input), "!=");
        assert_eq!(tokens.show_token(tokens.tokens()[2], input), "<=");
        assert_eq!(tokens.show_token(tokens.tokens()[3], input), ">=");
        assert_eq!(tokens.show_token(tokens.tokens()[4], input), "&&");
        assert_eq!(tokens.show_token(tokens.tokens()[5], input), "||");
    }

    #[test]
    fn test_single_vs_multi_character() {
        let tokens = Lexer::lex("= == ! != < <= > >=").unwrap();
        assert_eq!(tokens.len(), 8);
        
        let expected_types = [
            TokenKind::Eq, TokenKind::EqEq,
            TokenKind::Bang, TokenKind::BangEq,
            TokenKind::Lt, TokenKind::Lte,
            TokenKind::Gt, TokenKind::Gte,
        ];
        
        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_type(tokens.tokens()[i]), expected);
        }
    }

    #[test]
    fn test_invalid_single_characters() {
        // Test one character at a time to isolate the issue
        println!("Testing ~");
        assert!(Lexer::lex("~").is_err());
        println!("Testing ^");
        assert!(Lexer::lex("^").is_err());
        println!("Testing [");
        assert!(Lexer::lex("[").is_err());
        println!("Testing ]");  
        assert!(Lexer::lex("]").is_err());
    }

    #[test]
    fn test_invalid_multi_character_sequences() {
        // Single & and | should fail since only && and || are valid
        let result = Lexer::lex("&");
        assert!(result.is_err());
        match result {
            Err(ParserError::InvalidToken(msg)) => assert_eq!(msg, "&"),
            _ => panic!("Expected InvalidToken error for single &"),
        }

        let result = Lexer::lex("|");
        assert!(result.is_err());
        match result {
            Err(ParserError::InvalidToken(msg)) => assert_eq!(msg, "|"),
            _ => panic!("Expected InvalidToken error for single |"),
        }
    }

    #[test]
    fn test_unicode_in_identifiers() {
        // Non-ASCII characters in identifier position should fail
        let result = Lexer::lex("var🚀");
        assert!(result.is_err());
        
        let result = Lexer::lex("café");
        assert!(result.is_err());
        
        let result = Lexer::lex("变量");
        assert!(result.is_err());
    }

    #[test]
    fn test_control_characters() {
        // Various control characters should fail
        assert!(Lexer::lex("\x00").is_err()); // Null
        assert!(Lexer::lex("\x01").is_err()); // Start of heading
        assert!(Lexer::lex("\x02").is_err()); // Start of text
        assert!(Lexer::lex("\x08").is_err()); // Backspace
        assert!(Lexer::lex("\x0B").is_err()); // Vertical tab
        assert!(Lexer::lex("\x7F").is_err()); // Delete
    }
}
