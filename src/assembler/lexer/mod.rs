use crate::assembler::error::ParserError;
mod jump_table;
mod token;

pub use token::{Token, TokenKind};

pub struct Lexer<'s> {
    pub source: &'s str,
    pub start: usize,
}

type LexResult<T> = Result<T, ParserError>;

impl<'s> Lexer<'s> {
    pub fn new(source: &'s str) -> Lexer<'s> {
        Self { source, start: 0 }
    }

    pub fn source(&self) -> &'s str {
        self.source
    }

    pub fn lex(source: &'s str) -> LexResult<Vec<Token>> {
        let lexer = Lexer::new(source);
        lexer.lex_source()
    }

    fn input(&self) -> &'s str {
        self.source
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

    fn add_token(&mut self, kind: TokenKind, offset: u32, length: u32) -> Token {
        self.start += length as usize;
        let tok = Token {
            kind,
            offset,
            length,
        };

        tok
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
            let start_offset = (self.start - 1) as u32; // Include the semicolon
            let length = ("assert".len() + 1) as u32; // ';' + 'assert'
            // Don't manually advance self.start - add_token will do it
            return Ok(self.add_token(TokenKind::Assert, start_offset, length));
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

        // Don't consume newlines - let them be tokenized separately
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

    fn add_for_block(&mut self) -> LexResult<Token> {
        let start_offset = self.start as u32;
        let source = self.input().as_bytes();

        // We're positioned at the start of "FOR" - skip past it first
        self.start += 3; // Skip the initial "FOR"
        let mut nesting_level = 0; // Track nested FOR blocks (we've already consumed the first FOR)

        while self.start < source.len() {
            if self.check_word_at_position("ROF") {
                if nesting_level == 0 {
                    // Found the matching ROF for our initial FOR - include it in the token
                    self.start += 3; // Skip "ROF"
                    // Skip to end of line to consume any comment text after ROF
                    self.skip_to_end_of_line();
                    break;
                } else {
                    // This ROF matches a nested FOR
                    nesting_level -= 1;
                    self.start += 3; // Skip "ROF"
                    // Skip to end of line to consume any comment text after ROF
                    self.skip_to_end_of_line();
                }
            } else if self.check_word_at_position("FOR") {
                // Found a nested FOR
                nesting_level += 1;
                self.start += 3; // Skip "FOR"
            } else {
                self.start += 1;
            }
        }

        if nesting_level > 0 {
            return Err(ParserError::UnexpectedEof);
        }

        // Calculate the total length of the FOR token (from start of "FOR" to end of "ROF")
        let total_length = (self.start as u32) - start_offset;

        // Don't use add_token since we've already managed self.start position manually
        let tok = Token {
            kind: TokenKind::For,
            offset: start_offset,
            length: total_length,
        };
        Ok(tok)
    }

    fn find_line_start(&self) -> usize {
        let source = self.input().as_bytes();
        let mut pos = self.start;

        // Skip backwards to start of line, but don't go past whitespace on current line
        while pos > 0
            && source[pos - 1] != b'\n'
            && source[pos - 1] != b'\r'
            && source[pos - 1].is_ascii_whitespace()
        {
            pos -= 1;
        }
        pos
    }

    fn check_word_at_position(&self, word: &str) -> bool {
        let source = self.input().as_bytes();
        let word_bytes = word.as_bytes();

        // Check if we have enough characters
        if self.start + word_bytes.len() > source.len() {
            return false;
        }

        // Check if the word matches (case insensitive)
        for (i, &expected_byte) in word_bytes.iter().enumerate() {
            let actual_byte = source[self.start + i];
            if !actual_byte.eq_ignore_ascii_case(&expected_byte) {
                return false;
            }
        }

        // Check that the character after the word is not alphanumeric (word boundary)
        if self.start + word_bytes.len() < source.len() {
            let next_char = source[self.start + word_bytes.len()];
            if next_char.is_ascii_alphanumeric() || next_char == b'_' {
                return false;
            }
        }

        true
    }

    fn skip_to_end_of_line(&mut self) {
        let source = self.input().as_bytes();
        while self.start < source.len() {
            let byte = source[self.start];
            if byte == b'\n' || byte == b'\r' {
                break;
            }
            self.start += 1;
        }
    }

    fn skip_to_redcode_comment(&mut self) {
        let source = self.input();
        let bytes = source.as_bytes();

        let mut line_start = 0;

        while self.start < bytes.len() {
            // Check if we're at the start of a line
            if self.start == 0 || bytes[self.start - 1] == b'\n' || bytes[self.start - 1] == b'\r' {
                line_start = self.start;
            }

            // If we're at a semicolon, check if this line starts with ;redcode
            if bytes[self.start] == b';' {
                // Make sure the semicolon is at the beginning of the line (after optional whitespace)
                let mut pos = line_start;
                while pos < self.start
                    && bytes[pos].is_ascii_whitespace()
                    && bytes[pos] != b'\n'
                    && bytes[pos] != b'\r'
                {
                    pos += 1;
                }

                // If we reached the semicolon with only whitespace before it, check for "redcode"
                if pos == self.start {
                    let remaining = &source[self.start + 1..];
                    if remaining.len() >= 7 && remaining[..7].eq_ignore_ascii_case("redcode") {
                        // Found ;redcode at start of line - stop here so it gets tokenized normally
                        self.start = line_start;
                        return;
                    }
                }
            }

            self.start += 1;
        }

        // If we didn't find ;redcode at start of a line, reset to the beginning
        // This means there's no ;redcode comment, so process the whole file
        self.start = 0;
    }

    pub fn lex_once(&mut self) -> LexResult<Option<Token>> {
        // Skip any whitespace
        self.skip_whitespace();

        // Check if we've reached end of input
        if self.start >= self.input().len() {
            return Ok(None);
        }

        // Use jump table to handle the current byte
        let byte = self.input().as_bytes()[self.start];
        let handler = jump_table::BYTE_HANDLERS[byte as usize];
        let token = handler(self)?;

        Ok(Some(token))
    }

    fn lex_source(mut self) -> LexResult<Vec<Token>> {
        let mut output = Vec::new();
        // Skip everything before ;redcode comment if it exists
        self.skip_to_redcode_comment();

        while let Some(token) = self.lex_once()? {
            output.push(token);
        }

        Ok(output)
    }
}

impl Iterator for Lexer<'_> {
    type Item = LexResult<Token>;

    fn next(&mut self) -> Option<Self::Item> {
        self.lex_once().transpose()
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
            let token = tokens[i];
            assert_eq!(token.kind, expected_kind);
        }
    }

    #[test]
    fn test_brackets_and_braces() {
        let source = "[ ] { }";
        let tokens = Lexer::lex(source).unwrap();
        assert_eq!(tokens.len(), 4);

        let expected = [
            TokenKind::LeftSquare,
            TokenKind::RightSquare,
            TokenKind::LeftCurly,
            TokenKind::RightCurly,
        ];

        for (i, &expected_kind) in expected.iter().enumerate() {
            let token = tokens[i];
            assert_eq!(token.kind, expected_kind);
        }

        // Check token content
        assert_eq!(tokens[0].value(source), "[");
        assert_eq!(tokens[1].value(source), "]");
        assert_eq!(tokens[2].value(source), "{");
        assert_eq!(tokens[3].value(source), "}");
    }

    #[test]
    fn test_numbers() {
        let source = "0 123 456";
        let tokens = Lexer::lex(source).unwrap();
        assert_eq!(tokens.len(), 3);

        for i in 0..3 {
            let token = tokens[i];
            assert_eq!(token.kind, TokenKind::Number);
        }

        // Check token content
        assert_eq!(tokens[0].value(source), "0");
        assert_eq!(tokens[1].value(source), "123");
        assert_eq!(tokens[2].value(source), "456");
    }

    #[test]
    fn test_opcodes() {
        let source = "MOV ADD mov add";
        let tokens = Lexer::lex("MOV ADD mov add").unwrap();
        assert_eq!(tokens.len(), 4);

        assert_eq!(tokens[0].kind, TokenKind::Opcode);
        assert_eq!(tokens[1].kind, TokenKind::Opcode);
        assert_eq!(tokens[2].kind, TokenKind::Opcode);
        assert_eq!(tokens[3].kind, TokenKind::Opcode);

        assert_eq!(tokens[0].value(source), "MOV");
        assert_eq!(tokens[1].value(source), "ADD");
        assert_eq!(tokens[2].value(source), "mov");
        assert_eq!(tokens[3].value(source), "add");
    }

    #[test]
    fn test_identifiers() {
        let source = "variable loop1 _test";
        let tokens = Lexer::lex(source).unwrap();
        assert_eq!(tokens.len(), 3);

        for i in 0..3 {
            let token = tokens[i];
            assert_eq!(token.kind, TokenKind::Identifier);
        }

        assert_eq!(tokens[0].value(source), "variable");
        assert_eq!(tokens[1].value(source), "loop1");
        assert_eq!(tokens[2].value(source), "_test");
    }

    #[test]
    fn test_comments() {
        let source = "; This is a comment\nMOV";
        let tokens = Lexer::lex(source).unwrap();
        assert_eq!(tokens.len(), 3);

        let comment_token = tokens[0];
        let newline_token = tokens[1];
        let mov_token = tokens[2];

        assert_eq!(comment_token.kind, TokenKind::Comment);
        assert_eq!(newline_token.kind, TokenKind::Newline);
        assert_eq!(mov_token.kind, TokenKind::Opcode);

        assert_eq!(comment_token.value(source), " This is a comment");
    }

    #[test]
    fn test_comment_windows_newline() {
        let source = "; Windows comment\r\nADD";
        let tokens = Lexer::lex(source).unwrap();
        assert_eq!(tokens.len(), 3);

        let comment_token = tokens[0];
        assert_eq!(comment_token.kind, TokenKind::Comment);
        assert_eq!(comment_token.value(source), " Windows comment");

        let newline_token = tokens[1];
        assert_eq!(newline_token.kind, TokenKind::Newline);

        let add_token = tokens[2];
        assert_eq!(add_token.kind, TokenKind::Opcode);
        assert_eq!(add_token.value(source), "ADD");
    }

    #[test]
    fn test_inline_comment_tokenization() {
        // Test the specific case from pspace.red that's failing
        let input = "_COUNTER    equ #1 ;user-defined\n";
        let tokens = Lexer::lex(input).expect("Should lex successfully");

        // Check that we get the expected tokens
        let expected_kinds = [
            TokenKind::Identifier, // _COUNTER
            TokenKind::Equ,        // equ
            TokenKind::Hash,       // #
            TokenKind::Number,     // 1
            TokenKind::Comment,    // ;user-defined
            TokenKind::Newline,    // \n
        ];

        assert_eq!(
            tokens.len(),
            expected_kinds.len(),
            "Expected {} tokens, got {}",
            expected_kinds.len(),
            tokens.len()
        );

        for (i, &expected_kind) in expected_kinds.iter().enumerate() {
            let token = tokens[i];
            let actual_kind = token.kind;
            assert_eq!(
                actual_kind,
                expected_kind,
                "Token {} expected {:?}, got {:?}. Token value: '{}'",
                i,
                expected_kind,
                actual_kind,
                token.value(input)
            );
        }

        // Check the specific comment token content
        let comment_token = tokens[4];
        let comment_content = comment_token.value(input);
        assert_eq!(
            comment_content, "user-defined",
            "Comment token should contain ';user-defined', got '{}'",
            comment_content
        );
    }

    #[test]
    fn test_whitespace_handling() {
        let tokens = Lexer::lex("  MOV\t123\n  ADD  ").unwrap();
        assert_eq!(tokens.len(), 4); // Now includes newline token

        assert_eq!(tokens[0].kind, TokenKind::Opcode);
        assert_eq!(tokens[1].kind, TokenKind::Number);
        assert_eq!(tokens[2].kind, TokenKind::Newline);
        assert_eq!(tokens[3].kind, TokenKind::Opcode);
    }

    #[test]
    fn test_modifier_tokens() {
        let source = ".A .B .AB .X .F .I";
        let tokens = Lexer::lex(source).unwrap();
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
            let token = tokens[i];
            assert_eq!(token.kind, expected_kind);
        }

        // Check token content
        assert_eq!(tokens[0].value(source), ".A");
        assert_eq!(tokens[1].value(source), ".B");
        assert_eq!(tokens[2].value(source), ".AB");
        assert_eq!(tokens[3].value(source), ".X");
        assert_eq!(tokens[4].value(source), ".F");
        assert_eq!(tokens[5].value(source), ".I");
    }

    #[test]
    fn test_modifier_tokens_case_insensitive() {
        let source = ".a .b .ab .x .f .i";
        let tokens = Lexer::lex(source).unwrap();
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
            let token = tokens[i];
            assert_eq!(token.kind, expected_kind);
        }

        // Check token content (should preserve original case)
        assert_eq!(tokens[0].value(source), ".a");
        assert_eq!(tokens[1].value(source), ".b");
        assert_eq!(tokens[2].value(source), ".ab");
        assert_eq!(tokens[3].value(source), ".x");
        assert_eq!(tokens[4].value(source), ".f");
        assert_eq!(tokens[5].value(source), ".i");
    }

    #[test]
    fn test_opcode_with_modifiers() {
        let source = "MOV.A ADD.B CMP.AB JMP.X DIV.F NOP.I";
        let tokens = Lexer::lex(source).unwrap();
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
            let token = tokens[i];
            assert_eq!(token.kind, expected_kind);
        }

        // Check some token content
        assert_eq!(tokens[0].value(source), "MOV");
        assert_eq!(tokens[1].value(source), ".A");
        assert_eq!(tokens[2].value(source), "ADD");
        assert_eq!(tokens[3].value(source), ".B");
        assert_eq!(tokens[4].value(source), "CMP");
        assert_eq!(tokens[5].value(source), ".AB");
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
            assert_eq!(tokens[i].kind, expected);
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
            assert_eq!(tokens[i].kind, expected);
        }

        // Check token content
        assert_eq!(tokens[0].value(input), "==");
        assert_eq!(tokens[1].value(input), "!=");
        assert_eq!(tokens[2].value(input), "<=");
        assert_eq!(tokens[3].value(input), ">=");
        assert_eq!(tokens[4].value(input), "&&");
        assert_eq!(tokens[5].value(input), "||");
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
            assert_eq!(tokens[i].kind, expected);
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

    #[test]
    fn test_for_rof() {
        // Test missing ROF
        // Lexer::lex("for 5\ndat 0,0").unwrap_err();

        Lexer::lex("for 5\ndat 0,0\nrof").unwrap();
    }

    #[test]
    fn test_for_rof_trailing_whitespace() {
        // Test missing ROF
        // Lexer::lex("for 5\ndat 0,0").unwrap_err();

        Lexer::lex("for 5\ndat 0,0\nrof ").unwrap();
    }
    #[test]
    fn test_for_rof_trailing_newline() {
        // Test missing ROF
        // Lexer::lex("for 5\ndat 0,0").unwrap_err();

        Lexer::lex("for 5\ndat 0,0\nrof\n").unwrap();
    }

    #[test]
    fn test_for_rof_with_comment() {
        // Test ROF with trailing comment text (as per redcode spec)
        Lexer::lex("for 5\ndat 0,0\nrof this is a comment").unwrap();
    }

    #[test]
    fn test_for_rof_with_complex_comment() {
        // Test ROF with complex comment containing symbols and spaces
        Lexer::lex("for 3\nmov 0,1\nrof WARRIORS > 2").unwrap();
    }

    #[test]
    fn test_for_rof_with_comment_and_newline() {
        // Test ROF with comment followed by newline
        Lexer::lex("for 2\nnop\nrof some comment\n").unwrap();
    }

    #[test]
    fn test_nested_for_rof_with_comments() {
        // Test nested FOR/ROF blocks where both have comments
        Lexer::lex("for 2\n  for 3\n    dat 0,0\n  rof inner comment\nrof outer comment").unwrap();
    }

    #[test]
    fn test_for_rof_pspace_scenario() {
        // Test the specific case from pspace.red that was failing
        let input = "for WARRIORS > 2\n  slt #10,res\n  jmp win\nrof WARRIORS > 2";
        Lexer::lex(input).unwrap();
    }

    #[test]
    fn test_comment_with_dashes() {
        let input =
            ";-----------------------------------------------------------------------------";
        let tokens = Lexer::lex(input).unwrap();

        assert_eq!(tokens.len(), 1);
        let token = tokens[0];
        assert_eq!(token.kind, TokenKind::Comment);
        assert_eq!(
            token.value(input),
            "-----------------------------------------------------------------------------"
        );
    }

    #[test]
    fn test_aeka_problematic_section() {
        let input = "cnt         for     65\n            dat     0,0\n            rof\n;-----------------------------------------------------------------------------\n;  Launch vectors";

        println!("Input bytes around the problem area:");
        let bytes = input.as_bytes();
        for (i, &byte) in bytes.iter().enumerate() {
            if i >= 40 && i <= 80 {
                println!(
                    "  {}: {} ('{}')",
                    i,
                    byte,
                    if byte >= 32 && byte <= 126 {
                        byte as char
                    } else {
                        '?'
                    }
                );
            }
        }

        let result = Lexer::lex(input);
        match result {
            Ok(tokens) => {
                println!("Successfully lexed {} tokens:", tokens.len());
                for (i, token) in tokens.iter().enumerate() {
                    let (start, end) = token.span();
                    println!(
                        "  {}: {:?} = '{}' (bytes {}-{})",
                        i,
                        token.kind,
                        token.value(input),
                        start,
                        end
                    );
                }
            }
            Err(e) => {
                panic!("Lexing failed: {:?}", e);
            }
        }
    }

    #[test]
    fn test_line_info() {
        let input = "MOV $1, @variable ; Copy\nADD #5\n  SUB @2, #3";
        let tokens = Lexer::lex(input).unwrap();

        // Test first token (MOV) - should be at line 1, column 1
        let mov_token = tokens[0];
        let mov_line_info = mov_token.line_info(input);
        assert_eq!(mov_line_info.line, 1);
        assert_eq!(mov_line_info.column, 1);

        // Test token on second line (ADD) - should be at line 2, column 1
        let add_token = tokens
            .iter()
            .find(|&token| token.kind == TokenKind::Opcode && token.value(input) == "ADD")
            .expect("Should find ADD token");
        let add_line_info = add_token.line_info(input);
        assert_eq!(add_line_info.line, 2);
        assert_eq!(add_line_info.column, 1);

        // Test token on third line with indentation (SUB) - should be at line 3, column 3
        let sub_token = tokens
            .iter()
            .find(|&token| token.kind == TokenKind::Opcode && token.value(input) == "SUB")
            .expect("Should find SUB token");
        let sub_line_info = sub_token.line_info(input);
        assert_eq!(sub_line_info.line, 3);
        assert_eq!(sub_line_info.column, 3);

        // Test convenience method on Token
        let mov_line_info_via_token = mov_token.line_info(input);
        assert_eq!(mov_line_info_via_token.line, 1);
        assert_eq!(mov_line_info_via_token.column, 1);
    }
}
