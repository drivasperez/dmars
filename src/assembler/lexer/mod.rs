use crate::assembler::types::ParserError;
mod jump_table;
mod token;

pub use token::{Token, TokenBuf, TokenKind};

pub struct Lexer<'s> {
    pub tokens: TokenBuf<'s>,
    pub start: usize,
}

type LexResult<T> = Result<T, ParserError>;

impl<'s> Lexer<'s> {
    fn new(source: &'s str) -> Lexer<'s> {
        Self {
            tokens: TokenBuf::new(source),
            start: 0,
        }
    }

    pub fn lex(source: &'s str) -> LexResult<TokenBuf<'s>> {
        let lexer = Lexer::new(source);
        lexer.lex_source()
    }

    fn input(&self) -> &'s str {
        self.tokens.source()
    }

    fn peek(&self) -> Option<u8> {
        self.input().as_bytes().get(self.start).copied()
    }

    fn peek_next(&self) -> Option<u8> {
        self.input().as_bytes().get(self.start + 1).copied()
    }

    fn next(&mut self) -> Option<u8> {
        self.start += 1;
        self.input().as_bytes().get(self.start).copied()
    }

    fn add_token(&mut self, token_type: TokenKind, offset: u32, length: u32) -> Token {
        self.start += length as usize;
        self.tokens.push(token_type, offset, length)
    }

    fn scan_identifier(&self) -> LexResult<(usize, &str)> {
        let bytes = &self.input().as_bytes()[self.start..];
        let mut end = 0;

        // Fast ASCII identifier scanning
        for &byte in bytes {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => end += 1,
                0x80.. => {
                    // Non-ASCII in keyword position is an error
                    let c = self.input()[self.start..].chars().next().unwrap();
                    return Err(ParserError::InvalidToken(c.to_string()));
                }
                _ => break, // Whitespace or other delimiter
            }
        }

        let keyword = &self.input()[self.start..self.start + end];
        Ok((end, keyword))
    }

    fn add_keyword(&mut self, convert: &dyn Fn(&str) -> Option<TokenKind>) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let (length, keyword) = self.scan_identifier()?;

        let token_type = convert(keyword).unwrap_or(TokenKind::Identifier);
        Ok(self.add_token(token_type, start_offset, length as u32))
    }

    fn add_modifier(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let (length, text) = {
            // + 1 to offset to take the dot into account
            let bytes = &self.input().as_bytes()[(self.start + 1)..];
            let mut end = 0;

            for &byte in bytes {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => end += 1,
                    0x80.. => {
                        // Non-ASCII in keyword position is an error
                        let c = self.input()[self.start..].chars().next().unwrap();
                        return Err(ParserError::InvalidToken(c.to_string()));
                    }
                    _ => break, // Whitespace or other delimiter
                }
            }

            let keyword = &self.input()[self.start + 1..self.start + 1 + end];
            (end, keyword)
        };

        let token_kind = match text {
            t if t.eq_ignore_ascii_case("A") => TokenKind::DotA,
            t if t.eq_ignore_ascii_case("B") => TokenKind::DotB,
            t if t.eq_ignore_ascii_case("AB") => TokenKind::DotAB,
            t if t.eq_ignore_ascii_case("X") => TokenKind::DotX,
            t if t.eq_ignore_ascii_case("F") => TokenKind::DotF,
            t if t.eq_ignore_ascii_case("I") => TokenKind::DotI,
            _ => return Err(ParserError::InvalidToken(text.to_string())),
        };

        Ok(self.add_token(token_kind, start_offset, 1 + length as u32))
    }

    fn add_identifier(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let (length, _) = self.scan_identifier()?;

        Ok(self.add_token(TokenKind::Identifier, start_offset, length as u32))
    }

    fn add_number(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let bytes = &self.input().as_bytes()[self.start..];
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

    fn add_comment_or_assert(&mut self) -> LexResult<Token> {
        // Skip the semicolon
        self.start += 1;

        if self.input()[self.start..self.start + ("assert".len())].eq_ignore_ascii_case("assert") {
            self.start += "assert".len();
            return Ok(self.add_token(
                TokenKind::Assert,
                (self.start - 1) as u32,
                ("assert".len() + 1) as u32,
            ));
        }

        let start_offset = self.start as u32;
        let bytes = self.input().as_bytes();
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
        let bytes = self.input().as_bytes();
        while self.start < bytes.len() {
            match bytes[self.start] {
                b' ' | b'\t' | 0x0c => self.start += 1, // 0x0c is form feed
                _ => break,
            }
        }
    }

    fn skip_whitespace_no_newline(&mut self) {
        let bytes = self.input().as_bytes();
        while self.start < bytes.len() {
            match bytes[self.start] {
                b' ' | b'\t' | 0x0c => self.start += 1, // 0x0c is form feed
                _ => break,
            }
        }
    }

    fn add_newline(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let bytes = self.input().as_bytes();
        
        // Handle both \r\n and \n
        let mut length = 1;
        if self.start < bytes.len() && bytes[self.start] == b'\r' {
            if self.start + 1 < bytes.len() && bytes[self.start + 1] == b'\n' {
                length = 2; // \r\n
            }
        }
        
        Ok(self.add_token(TokenKind::Newline, start_offset, length))
    }

    fn lex_source(mut self) -> LexResult<TokenBuf<'s>> {
        while self.start < self.input().len() {
            // Skip any whitespace
            self.skip_whitespace();

            // Check if we've reached end of input
            if self.start >= self.input().len() {
                break;
            }

            // Use jump table to handle the current byte
            let byte = self.input().as_bytes()[self.start];
            let handler = jump_table::BYTE_HANDLERS[byte as usize];
            let _token = handler(&mut self)?;
        }

        Ok(self.tokens)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn test_single_byte_tokens() {
        let tokens = Lexer::lex(",$#@+-*/%=<>!()[]{}").expect("Lexing should succeed");
        assert_eq!(tokens.len(), 19);

        let expected = [
            TokenKind::Comma,
            TokenKind::Dollar,
            TokenKind::Hash,
            TokenKind::At,
            TokenKind::Plus,
            TokenKind::Minus,
            TokenKind::Star,
            TokenKind::Slash,
            TokenKind::Percent,
            TokenKind::Eq,
            TokenKind::LeftAngle,
            TokenKind::RightAngle,
            TokenKind::Bang,
            TokenKind::LeftParen,
            TokenKind::RightParen,
            TokenKind::LeftSquare,
            TokenKind::RightSquare,
            TokenKind::LeftCurly,
            TokenKind::RightCurly,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), expected_kind);
        }
    }

    #[test]
    fn test_brackets_and_braces() {
        let tokens = Lexer::lex("[ ] { }").unwrap();
        assert_eq!(tokens.len(), 4);

        let expected = [
            TokenKind::LeftSquare,
            TokenKind::RightSquare,
            TokenKind::LeftCurly,
            TokenKind::RightCurly,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), expected_kind);
        }

        // Check token content
        assert_eq!(tokens.show_token(tokens.tokens()[0]), "[");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), "]");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), "{");
        assert_eq!(tokens.show_token(tokens.tokens()[3]), "}");
    }

    #[test]
    fn test_numbers() {
        let tokens = Lexer::lex("0 123 456").unwrap();
        assert_eq!(tokens.len(), 3);

        for i in 0..3 {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), TokenKind::Number);
        }

        // Check token content
        assert_eq!(tokens.show_token(tokens.tokens()[0]), "0");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), "123");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), "456");
    }

    #[test]
    fn test_opcodes() {
        let buf = Lexer::lex("MOV ADD mov add").unwrap();
        assert_eq!(buf.len(), 4);

        let tokens = buf.tokens();
        assert_eq!(tokens[0].kind(&buf), TokenKind::Opcode);
        assert_eq!(tokens[1].kind(&buf), TokenKind::Opcode);
        assert_eq!(tokens[2].kind(&buf), TokenKind::Opcode);
        assert_eq!(tokens[3].kind(&buf), TokenKind::Opcode);

        assert_eq!(tokens[0].value(&buf), "MOV");
        assert_eq!(tokens[1].value(&buf), "ADD");
        assert_eq!(tokens[2].value(&buf), "mov");
        assert_eq!(tokens[3].value(&buf), "add");
    }

    #[test]
    fn test_identifiers() {
        let tokens = Lexer::lex("variable loop1 _test").unwrap();
        assert_eq!(tokens.len(), 3);

        for i in 0..3 {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), TokenKind::Identifier);
        }

        assert_eq!(tokens.show_token(tokens.tokens()[0]), "variable");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), "loop1");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), "_test");
    }

    #[test]
    fn test_comments() {
        let tokens = Lexer::lex("; This is a comment\nMOV").unwrap();
        assert_eq!(tokens.len(), 2);

        let comment_token = tokens.tokens()[0];
        let mov_token = tokens.tokens()[1];

        assert_eq!(tokens.token_kind(comment_token), TokenKind::Comment);
        assert_eq!(tokens.token_kind(mov_token), TokenKind::Opcode);

        assert_eq!(tokens.show_token(comment_token), " This is a comment");
    }

    #[test]
    fn test_comment_windows_newline() {
        let tokens = Lexer::lex("; Windows comment\r\nADD").unwrap();
        assert_eq!(tokens.len(), 2);

        let comment_token = tokens.tokens()[0];
        assert_eq!(tokens.token_kind(comment_token), TokenKind::Comment);
        assert_eq!(tokens.show_token(comment_token,), " Windows comment");
    }

    #[test]
    fn test_whitespace_handling() {
        let tokens = Lexer::lex("  MOV\t123\n  ADD  ").unwrap();
        assert_eq!(tokens.len(), 4); // Now includes newline token

        assert_eq!(tokens.token_kind(tokens.tokens()[0]), TokenKind::Opcode);
        assert_eq!(tokens.token_kind(tokens.tokens()[1]), TokenKind::Number);
        assert_eq!(tokens.token_kind(tokens.tokens()[2]), TokenKind::Newline);
        assert_eq!(tokens.token_kind(tokens.tokens()[3]), TokenKind::Opcode);
    }

    #[test]
    fn test_modifier_tokens() {
        let tokens = Lexer::lex(".A .B .AB .X .F .I").unwrap();
        assert_eq!(tokens.len(), 6);

        let expected = [
            TokenKind::DotA,
            TokenKind::DotB,
            TokenKind::DotAB,
            TokenKind::DotX,
            TokenKind::DotF,
            TokenKind::DotI,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), expected_kind);
        }

        // Check token content
        assert_eq!(tokens.show_token(tokens.tokens()[0]), ".A");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), ".B");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), ".AB");
        assert_eq!(tokens.show_token(tokens.tokens()[3]), ".X");
        assert_eq!(tokens.show_token(tokens.tokens()[4]), ".F");
        assert_eq!(tokens.show_token(tokens.tokens()[5]), ".I");
    }

    #[test]
    fn test_modifier_tokens_case_insensitive() {
        let tokens = Lexer::lex(".a .b .ab .x .f .i").unwrap();
        assert_eq!(tokens.len(), 6);

        let expected = [
            TokenKind::DotA,
            TokenKind::DotB,
            TokenKind::DotAB,
            TokenKind::DotX,
            TokenKind::DotF,
            TokenKind::DotI,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), expected_kind);
        }

        // Check token content (should preserve original case)
        assert_eq!(tokens.show_token(tokens.tokens()[0]), ".a");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), ".b");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), ".ab");
        assert_eq!(tokens.show_token(tokens.tokens()[3]), ".x");
        assert_eq!(tokens.show_token(tokens.tokens()[4]), ".f");
        assert_eq!(tokens.show_token(tokens.tokens()[5]), ".i");
    }

    #[test]
    fn test_opcode_with_modifiers() {
        let tokens = Lexer::lex("MOV.A ADD.B CMP.AB JMP.X DIV.F NOP.I").unwrap();
        assert_eq!(tokens.len(), 12);

        let expected = [
            TokenKind::Opcode,
            TokenKind::DotA,
            TokenKind::Opcode,
            TokenKind::DotB,
            TokenKind::Opcode,
            TokenKind::DotAB,
            TokenKind::Opcode,
            TokenKind::DotX,
            TokenKind::Opcode,
            TokenKind::DotF,
            TokenKind::Opcode,
            TokenKind::DotI,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens.tokens()[i];
            assert_eq!(tokens.token_kind(token), expected_kind);
        }

        // Check some token content
        assert_eq!(tokens.show_token(tokens.tokens()[0]), "MOV");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), ".A");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), "ADD");
        assert_eq!(tokens.show_token(tokens.tokens()[3]), ".B");
        assert_eq!(tokens.show_token(tokens.tokens()[4]), "CMP");
        assert_eq!(tokens.show_token(tokens.tokens()[5]), ".AB");
    }

    #[test]
    fn test_invalid_modifier_tokens() {
        // Invalid modifier should result in an error
        let result = Lexer::lex(".Z");
        assert!(result.is_err());
        match result {
            Err(ParserError::InvalidToken(msg)) => assert_eq!(msg, "Z"),
            _ => panic!("Expected InvalidToken error for .Z"),
        }

        // Another invalid modifier
        let result = Lexer::lex(".XY");
        assert!(result.is_err());
        match result {
            Err(ParserError::InvalidToken(msg)) => assert_eq!(msg, "XY"),
            _ => panic!("Expected InvalidToken error for .XY"),
        }
    }

    #[test]
    fn test_mixed_assembly() {
        let tokens = Lexer::lex("MOV $1, @variable ; Copy constant to variable").unwrap();
        assert_eq!(tokens.len(), 7);

        let expected_types = [
            TokenKind::Opcode,
            TokenKind::Dollar,
            TokenKind::Number,
            TokenKind::Comma,
            TokenKind::At,
            TokenKind::Identifier,
            TokenKind::Comment,
        ];

        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_kind(tokens.tokens()[i]), expected);
        }
    }

    #[test]
    fn test_multi_character_tokens() {
        let input = "== != <= >= && ||";
        let tokens = Lexer::lex(input).unwrap();
        assert_eq!(tokens.len(), 6);

        let expected_types = [
            TokenKind::EqEq,
            TokenKind::BangEq,
            TokenKind::LeftAngleEq,
            TokenKind::RightAngleEq,
            TokenKind::AndAnd,
            TokenKind::OrOr,
        ];

        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_kind(tokens.tokens()[i]), expected);
        }

        // Check token content
        assert_eq!(tokens.show_token(tokens.tokens()[0]), "==");
        assert_eq!(tokens.show_token(tokens.tokens()[1]), "!=");
        assert_eq!(tokens.show_token(tokens.tokens()[2]), "<=");
        assert_eq!(tokens.show_token(tokens.tokens()[3]), ">=");
        assert_eq!(tokens.show_token(tokens.tokens()[4]), "&&");
        assert_eq!(tokens.show_token(tokens.tokens()[5]), "||");
    }

    #[test]
    fn test_single_vs_multi_character() {
        let tokens = Lexer::lex("= == ! != < <= > >=").unwrap();
        assert_eq!(tokens.len(), 8);

        let expected_types = [
            TokenKind::Eq,
            TokenKind::EqEq,
            TokenKind::Bang,
            TokenKind::BangEq,
            TokenKind::LeftAngle,
            TokenKind::LeftAngleEq,
            TokenKind::RightAngle,
            TokenKind::RightAngleEq,
        ];

        for (i, &expected) in expected_types.iter().enumerate() {
            assert_eq!(tokens.token_kind(tokens.tokens()[i]), expected);
        }
    }

    #[test]
    fn test_invalid_single_characters() {
        // Test one character at a time to isolate the issue
        println!("Testing ~");
        assert!(Lexer::lex("~").is_err());
        println!("Testing ^");
        assert!(Lexer::lex("^").is_err());
        // Note: [ and ] are now valid tokens, so removed from this test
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
