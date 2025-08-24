use crate::asm::cursor::Cursor;
use crate::asm::types::Span;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PreprocessorError {
    #[error("Unexpected end of file")]
    UnexpectedEof,
    #[error("Unexpected token: '{0}'")]
    UnexpectedChar(char),
    #[error("Unknown keyword")]
    UnknownKeyword,
}

#[inline]
fn is_ident_ascii(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn ascii_eq_ci(a: u8, b: u8) -> bool {
    a.to_ascii_lowercase() == b.to_ascii_lowercase()
}

// Case-insensitive, word-bounded keyword match at `pos`
fn at_kw_ci(bytes: &[u8], pos: usize, kw: &[u8]) -> bool {
    let end = pos + kw.len();
    if end > bytes.len() {
        return false;
    }

    // previous boundary
    if pos > 0 && is_ident_ascii(bytes[pos - 1]) {
        return false;
    }

    // compare case-insensitive
    for i in 0..kw.len() {
        if !ascii_eq_ci(bytes[pos + i], kw[i]) {
            return false;
        }
    }

    // next boundary
    if end < bytes.len() && is_ident_ascii(bytes[end]) {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PTokenKind {
    Whitespace,
    Opcode,
    Equ,
    For,
    Rof,
    Ident,
    Number,
    Colon,
    Comma,
    LParen,
    RParen,
    Op,
    Hash,
    Ampersand,
    At,
    Dot,
    Comment,
    Newline,
    RawString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PToken {
    span: Span,
    kind: PTokenKind,
}

impl PToken {
    pub fn show(&self, s: &str) -> String {
        format!(
            "{:?}: '{}'",
            self.kind,
            &s[self.span.start()..self.span.end()]
        )
    }
}

macro_rules! lex_single_char {
    ($name:ident, $kind:expr) => {
        fn $name(&mut self) -> LexResult<()> {
            self.bump();
            self.add_token($kind);

            Ok(())
        }
    };
}

macro_rules! lex_two_char_op {
    ($name:ident, $next_char:tt) => {
        fn $name(&mut self) -> LexResult<()> {
            self.bump().ok_or(PreprocessorError::UnexpectedEof)?;

            match self.peek() {
                Some($next_char) => {
                    self.bump();
                    self.add_token(PTokenKind::Op);
                }
                _ => self.add_token(PTokenKind::Op),
            }

            Ok(())
        }
    };
}

#[derive(Debug, Copy, Clone)]
enum LexerMode {
    Default,
    ParsingForExpression,
    ParsingForBody,
    ParsingEquDefn,
}

pub struct Lexer<'s> {
    cursor: Cursor<'s>,
    output: Vec<PToken>,
    mode: LexerMode,
    for_nesting_level: u32,
    token_start: usize,
}

type LexResult<T> = Result<T, PreprocessorError>;

impl<'s> Lexer<'s> {
    pub fn new(input: &'s str) -> Self {
        Lexer {
            cursor: Cursor::new(input),
            output: Vec::new(),
            mode: LexerMode::Default,
            for_nesting_level: 0,
            token_start: 0,
        }
    }

    pub fn tokens(self) -> Vec<PToken> {
        self.output
    }

    pub fn lex_to_end(&mut self) -> LexResult<()> {
        while self.lex_once()?.is_some() {}

        Ok(())
    }

    pub fn lex_once(&mut self) -> LexResult<Option<()>> {
        match self.peek() {
            None => return Ok(None),
            Some(_) => match self.mode {
                LexerMode::ParsingEquDefn => {
                    return self.lex_equ_definition().map(Some);
                }
                LexerMode::ParsingForExpression => {
                    return self.lex_for_expression().map(Some);
                }
                LexerMode::ParsingForBody => {
                    return self.lex_for_body().map(Some);
                }
                LexerMode::Default => {
                    return self.lex_token_default().map(Some);
                }
            },
        }
    }

    lex_single_char!(lex_colon, PTokenKind::Colon);
    lex_single_char!(lex_comma, PTokenKind::Comma);
    lex_single_char!(lex_at, PTokenKind::At);
    lex_single_char!(lex_dot, PTokenKind::Dot);
    lex_single_char!(lex_lparen, PTokenKind::LParen);
    lex_single_char!(lex_rparen, PTokenKind::RParen);
    lex_single_char!(lex_one_char_op, PTokenKind::Op);
    lex_single_char!(lex_hash, PTokenKind::Hash);

    fn bump(&mut self) -> Option<u8> {
        self.cursor.bump()
    }

    fn peek(&mut self) -> Option<u8> {
        self.cursor.peek()
    }

    fn peek_two(&mut self) -> Option<u8> {
        self.cursor.peek_two()
    }

    fn advance_to_newline_or_eof(&mut self) -> bool {
        self.cursor.advance_to_newline_or_eof()
    }

    fn advance_to_newline_or_semicolon_or_eof(&mut self) -> Option<u8> {
        self.cursor.advance_to_byte3(b'\n', b'\r', b';')
    }

    fn add_token(&mut self, kind: PTokenKind) {
        let length = self.cursor.pos() - self.token_start;
        self.output.push(PToken {
            span: Span::new(self.token_start, length),
            kind,
        });
        self.token_start = self.cursor.pos(); // Reset for next token
    }

    lex_two_char_op!(lex_lt, b'=');
    lex_two_char_op!(lex_gt, b'=');
    lex_two_char_op!(lex_eq, b'=');

    fn lex_amp(&mut self) -> LexResult<()> {
        match self.peek_two().ok_or(PreprocessorError::UnexpectedEof)? {
            b'&' => {
                self.bump();
                self.bump();

                self.add_token(PTokenKind::Op);
            }
            _ => {
                self.bump();
                self.add_token(PTokenKind::Ampersand);
            }
        }
        Ok(())
    }

    fn lex_not(&mut self) -> LexResult<()> {
        match self.peek_two().ok_or(PreprocessorError::UnexpectedEof)? {
            b'=' => {
                self.bump();
                self.bump();

                self.add_token(PTokenKind::Op);
                Ok(())
            }
            other => Err(PreprocessorError::UnexpectedChar(other as char)),
        }
    }

    fn lex_and_and(&mut self) -> LexResult<()> {
        match self.peek_two().ok_or(PreprocessorError::UnexpectedEof)? {
            b'&' => {
                self.bump();
                self.bump();

                self.add_token(PTokenKind::Op);
                Ok(())
            }
            other => Err(PreprocessorError::UnexpectedChar(other as char)),
        }
    }

    fn lex_or_or(&mut self) -> LexResult<()> {
        match self.peek_two().ok_or(PreprocessorError::UnexpectedEof)? {
            b'|' => {
                self.bump();
                self.bump();

                self.add_token(PTokenKind::Op);
                Ok(())
            }
            other => Err(PreprocessorError::UnexpectedChar(other as char)),
        }
    }

    fn lex_newline(&mut self) -> LexResult<()> {
        match self.bump().ok_or(PreprocessorError::UnexpectedEof)? {
            b'\n' => self.add_token(PTokenKind::Newline),
            b'\r' => match self.peek() {
                Some(b'\n') => {
                    self.bump();
                    self.add_token(PTokenKind::Newline)
                }
                _ => panic!("Expected newline after carriage return"),
            },
            other => return Err(PreprocessorError::UnexpectedChar(other as char)),
        }

        Ok(())
    }

    fn lex_whitespace(&mut self) -> LexResult<()> {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.bump();
            } else {
                break;
            }
        }

        self.add_token(PTokenKind::Whitespace);
        Ok(())
    }

    fn lex_keyword(&mut self, keyword: &str, kind: PTokenKind) -> LexResult<()> {
        if at_kw_ci(self.cursor.bytes(), self.cursor.pos(), keyword.as_bytes()) {
            // Advance cursor past the keyword
            for _ in 0..keyword.len() {
                self.bump();
            }
            self.add_token(kind);
            Ok(())
        } else {
            Err(PreprocessorError::UnknownKeyword)
        }
    }

    fn lex_for(&mut self) -> LexResult<()> {
        match self.lex_keyword("for", PTokenKind::For) {
            Ok(()) => {
                self.for_nesting_level += 1;
                self.mode = LexerMode::ParsingForExpression;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn lex_rof(&mut self) -> LexResult<()> {
        match self.lex_keyword("rof", PTokenKind::Rof) {
            Ok(()) => {
                self.mode = LexerMode::Default;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn lex_equ(&mut self) -> LexResult<()> {
        match self.lex_keyword("equ", PTokenKind::Equ) {
            Ok(()) => {
                self.mode = LexerMode::ParsingEquDefn;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn lex_equ_definition(&mut self) -> LexResult<()> {
        // Use memchr to quickly advance to the next terminator
        match self.advance_to_newline_or_semicolon_or_eof() {
            Some(b'\n') | Some(b'\r') | Some(b';') | None => {
                // Found terminator or EOF - emit the EQU definition
                self.add_token(PTokenKind::RawString);
                self.mode = LexerMode::Default;
                Ok(())
            }
            _ => unreachable!(
                "advance_to_newline_or_semicolon_or_eof should only return newline, semicolon, or None"
            ),
        }
    }

    fn lex_for_expression(&mut self) -> LexResult<()> {
        // Check for terminators first
        match self.peek() {
            Some(b'\n') | Some(b'\r') => {
                // Newline terminates expression, switch to body mode and process the newline
                self.mode = LexerMode::ParsingForBody;
                return self.lex_newline();
            }
            Some(b';') => {
                // Comment terminates expression, switch to body mode and process the comment
                self.mode = LexerMode::ParsingForBody;
                return self.lex_comment();
            }
            None => {
                // EOF - shouldn't happen but handle gracefully
                self.mode = LexerMode::Default;
                return Ok(());
            }
            _ => {}
        }

        let result = self.lex_token_default();

        result
    }

    fn lex_token_default(&mut self) -> LexResult<()> {
        // This contains the main token dispatch logic from lex_once()
        match self.peek().unwrap() {
            b' ' | b'\t' => self.lex_whitespace(),
            b'\n' | b'\r' => self.lex_newline(),
            b';' => self.lex_comment(),
            b'@' => self.lex_at(),
            b'.' => self.lex_dot(),
            b'a' | b'A' => self
                .lex_keyword("add", PTokenKind::Opcode)
                .or_else(|_| self.lex_ident()),
            b'c' | b'C' => self
                .lex_keyword("cmp", PTokenKind::Opcode)
                .or_else(|_| self.lex_ident()),
            b'd' | b'D' => self
                .lex_keyword("dat", PTokenKind::Opcode)
                .or_else(|_| self.lex_keyword("div", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("djn", PTokenKind::Opcode))
                .or_else(|_| self.lex_ident()),
            b'e' | b'E' => self.lex_equ().or_else(|_| self.lex_ident()),
            b'f' | b'F' => self.lex_for().or_else(|_| self.lex_ident()),
            b'j' | b'J' => self
                .lex_keyword("jmp", PTokenKind::Opcode)
                .or_else(|_| self.lex_keyword("jmz", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("jmn", PTokenKind::Opcode))
                .or_else(|_| self.lex_ident()),
            b'l' | b'L' => self
                .lex_keyword("ldp", PTokenKind::Opcode)
                .or_else(|_| self.lex_ident()),
            b'm' | b'M' => self
                .lex_keyword("mod", PTokenKind::Opcode)
                .or_else(|_| self.lex_keyword("mov", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("mul", PTokenKind::Opcode))
                .or_else(|_| self.lex_ident()),
            b'n' | b'N' => self
                .lex_keyword("nop", PTokenKind::Opcode)
                .or_else(|_| self.lex_ident()),
            b'r' | b'R' => self.lex_rof().or_else(|_| self.lex_ident()),
            b's' | b'S' => self
                .lex_keyword("sub", PTokenKind::Opcode)
                .or_else(|_| self.lex_keyword("spl", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("slt", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("seq", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("sne", PTokenKind::Opcode))
                .or_else(|_| self.lex_keyword("stp", PTokenKind::Opcode))
                .or_else(|_| self.lex_ident()),
            b':' => self.lex_colon(),
            b',' => self.lex_comma(),
            b'(' => self.lex_lparen(),
            b')' => self.lex_rparen(),
            b'<' => self.lex_lt(),
            b'>' => self.lex_gt(),
            b'=' => self.lex_eq(),
            b'!' => self.lex_not(),
            b'|' => self.lex_or_or(),
            b'&' => self.lex_amp(),
            b'#' => self.lex_hash(),
            b'+' | b'-' | b'*' | b'/' | b'%' => self.lex_one_char_op(),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.lex_ident(),
            b if b.is_ascii_digit() => self.lex_number(),
            _ => panic!("Unexpected character: {}", self.peek().unwrap() as char),
        }
    }

    fn lex_for_body(&mut self) -> LexResult<()> {
        // Process line-by-line: collect entire lines and analyze each for FOR/ROF keywords
        let start_pos = self.cursor.pos();
        let mut pos = start_pos;
        let line_start = pos;
        
        // Get bytes reference in a limited scope to avoid borrow issues
        let (line_end, has_newline, bytes_len) = {
            let bytes = self.cursor.bytes();
            
            // Find the end of the current line
            while pos < bytes.len() && bytes[pos] != b'\n' && bytes[pos] != b'\r' {
                pos += 1;
            }
            
            let line_end = pos;
            let has_newline = pos < bytes.len() && (bytes[pos] == b'\n' || bytes[pos] == b'\r');
            (line_end, has_newline, bytes.len())
        };
        
        // Analyze this line for FOR/ROF keywords
        let line_bytes = {
            let bytes = self.cursor.bytes();
            &bytes[line_start..line_end]
        };
        
        let mut line_pos = 0;
        while line_pos < line_bytes.len() {
            // Skip whitespace
            while line_pos < line_bytes.len() && (line_bytes[line_pos] == b' ' || line_bytes[line_pos] == b'\t') {
                line_pos += 1;
            }
            
            // Check for keywords at this position
            if line_pos < line_bytes.len() {
                if at_kw_ci(line_bytes, line_pos, b"for") {
                    // Found nested FOR, increment nesting level
                    self.for_nesting_level += 1;
                    line_pos += 3; // Skip past "for"
                } else if at_kw_ci(line_bytes, line_pos, b"rof") {
                    // Found ROF on this line - check if it's terminating
                    if self.for_nesting_level == 1 {
                        // This ROF will close our FOR block
                        // Position cursor at start of this line so ROF gets processed separately
                        while self.cursor.pos() < line_start {
                            self.cursor.advance(1);
                        }
                        
                        if self.token_start < line_start {
                            // We have content to emit before this ROF line
                            self.add_token(PTokenKind::RawString);
                        }
                        self.mode = LexerMode::Default;
                        return Ok(());
                    } else {
                        // Non-terminating ROF, decrement nesting level
                        self.for_nesting_level -= 1;
                        line_pos += 3; // Skip past "rof"
                    }
                } else {
                    // Regular character, move forward
                    line_pos += 1;
                }
            }
        }
        
        // We've analyzed the current line and it doesn't contain a terminating ROF
        // Now check if the next line contains a terminating ROF
        let mut final_pos = line_end;
        if has_newline {
            let peek_result = {
                let bytes = self.cursor.bytes();
                
                // We're at a newline - peek ahead to the next line
                let mut peek_pos = line_end + 1; // Move past newline
                
                // Skip whitespace at start of next line
                while peek_pos < bytes.len() && (bytes[peek_pos] == b' ' || bytes[peek_pos] == b'\t') {
                    peek_pos += 1;
                }
                
                // Check if next line starts with ROF that would terminate
                peek_pos < bytes.len() && at_kw_ci(bytes, peek_pos, b"rof") && self.for_nesting_level == 1
            };
            
            if peek_result {
                // Next line has terminating ROF - emit current content and switch back
                while self.cursor.pos() < line_end {
                    self.cursor.advance(1);
                }
                if self.token_start < line_end {
                    self.add_token(PTokenKind::RawString);
                }
                self.mode = LexerMode::Default;
                return Ok(());
            } else {
                // Include the newline in our consumption
                final_pos = line_end + 1;
            }
        }
        
        // Advance cursor to the final position
        while self.cursor.pos() < final_pos && !self.cursor.eof() {
            self.cursor.advance(1);
        }
        
        // Check for EOF
        if final_pos >= bytes_len {
            // EOF reached before finding matching ROF
            self.add_token(PTokenKind::RawString);
            self.mode = LexerMode::Default;
        }
        
        Ok(())
    }

    fn lex_ident(&mut self) -> LexResult<()> {
        while let Some(b) = self.peek() {
            if is_ident_ascii(b) {
                self.bump();
            } else {
                break;
            }
        }
        self.add_token(PTokenKind::Ident);

        Ok(())
    }

    fn lex_number(&mut self) -> LexResult<()> {
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.bump();
            } else {
                break;
            }
        }
        self.add_token(PTokenKind::Number);
        Ok(())
    }

    fn lex_comment(&mut self) -> LexResult<()> {
        // Use memchr to quickly advance to the next newline
        // (or the end of the file)
        self.advance_to_newline_or_eof();
        self.add_token(PTokenKind::Comment);
        Ok(())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn load_warrior(name: &str) -> String {
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");

        let warrior_path = warriors_dir.join(format!("{}.red", name));
        let warrior_content = std::fs::read_to_string(warrior_path).unwrap();

        warrior_content
    }

    fn tokenize(input: &str) -> Vec<String> {
        let mut lexer = Lexer::new(input);

        lexer.lex_to_end().unwrap();

        lexer
            .tokens()
            .into_iter()
            .map(|token| token.show(input))
            .collect()
    }

    fn tokenize_raw(input: &str) -> Vec<PToken> {
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        lexer.tokens()
    }

    macro_rules! snapshot_warrior {
        ($name:ident) => {
            mod $name {
                use super::*;
                #[test]
                fn snapshot() {
                    let warrior_content = load_warrior(stringify!($name));
                    let tokens = tokenize(&warrior_content);
                    insta::assert_debug_snapshot!(tokens);
                }
            }
        };
    }

    #[test]
    fn test_for_rof_parsing() {
        let input =
            "for ROUNDS > 10\n  for WARRIORS <= 2\n    nested content\n  rof\n  outer content\nrof";
        println!("Input: '{}'", input);
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();

        let tokens = lexer.tokens();
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start();
            let end = token.span.end();
            println!(
                "Token {}: {:?} span {}..{} = '{}'",
                i,
                token.kind,
                start,
                end,
                &input[start..end]
            );
        }
    }

    #[test]
    fn test_nested_for_rof() {
        // Test deeply nested FOR...ROF blocks to ensure nesting counter works correctly
        let input = "for A\n  outer start\n  for B\n    middle start\n    for C\n      inner content\n    rof C\n    middle end\n  rof B\n  outer end\nrof A";
        println!("Nested FOR input: '{}'", input);
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();

        let tokens = lexer.tokens();
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start();
            let end = token.span.end();
            println!(
                "Token {}: {:?} span {}..{} = '{}'",
                i,
                token.kind,
                start,
                end,
                &input[start..end]
            );
        }

        // Verify we get the expected structure:
        // For, Whitespace, Ident, Newline, RawString, Rof, Whitespace, Ident
        assert_eq!(tokens.len(), 8);
        assert_eq!(tokens[0].kind, PTokenKind::For);
        assert_eq!(tokens[4].kind, PTokenKind::RawString); // The entire nested body
        assert_eq!(tokens[5].kind, PTokenKind::Rof);
    }

    #[test]
    fn test_for_with_comment() {
        // Test FOR with comment terminator
        let input = "for CONDITION ; this is a comment\n  body content\nrof";
        println!("FOR with comment: '{}'", input);
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();

        let tokens = lexer.tokens();
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start();
            let end = token.span.end();
            println!(
                "Token {}: {:?} span {}..{} = '{}'",
                i,
                token.kind,
                start,
                end,
                &input[start..end]
            );
        }

        // Should have: For, Whitespace, Ident, Whitespace, Comment, RawString, Rof
        assert!(tokens.iter().any(|t| t.kind == PTokenKind::Comment));
        assert!(tokens.iter().any(|t| t.kind == PTokenKind::RawString));
    }

    #[test]
    fn test_keyword_boundary_detection() {
        // Test that "FORMAT" is not lexed as "FOR" + "MAT"
        let input = "FORMAT";
        let tokens = tokenize(input);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0], "Ident: 'FORMAT'");
    }

    #[test]
    fn test_for_keyword_exact_match() {
        // Test that "FOR" by itself is correctly lexed as a FOR token
        let input = "for";
        let tokens = tokenize(input);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0], "For: 'for'");
    }

    #[test]
    fn test_equ_keyword_boundary() {
        // Test that "EQUATION" is not lexed as "EQU" + "ATION"
        let input = "EQUATION";
        let tokens = tokenize(input);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0], "Ident: 'EQUATION'");
    }

    #[test]
    fn test_opcode_keyword_boundaries() {
        // Test various opcodes with suffixes
        let test_cases = vec![
            ("ADDITIVE", "Ident: 'ADDITIVE'"),
            ("COMPARISON", "Ident: 'COMPARISON'"),
            ("MOVEMENT", "Ident: 'MOVEMENT'"),
            ("add", "Opcode: 'add'"),
            ("cmp", "Opcode: 'cmp'"),
            ("mov", "Opcode: 'mov'"),
        ];

        for (input, expected) in test_cases {
            let tokens = tokenize(input);
            assert_eq!(tokens.len(), 1, "Failed for input: {}", input);
            assert_eq!(tokens[0], expected, "Failed for input: {}", input);
        }
    }

    #[test]
    fn test_keyword_with_underscores() {
        // Test that identifiers with underscores don't match keywords
        let input = "for_loop";
        let tokens = tokenize(input);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0], "Ident: 'for_loop'");
    }

    #[test]
    fn test_rof_in_comment_does_not_close_for_block() {
        // Test that "rof" inside a comment does not close the FOR block
        let input = "for CONDITION\n  some code ; this comment mentions rof but should not close\n  more code\nrof";

        // Should have: For, Whitespace, Ident, Newline, RawString, Rof
        // The RawString should contain everything from "  some code" to "  more code\n"
        // and should NOT be prematurely terminated by the "rof" in the comment
        let tokens_raw = tokenize_raw(input);
        let raw_string_token = tokens_raw
            .iter()
            .find(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let raw_string_content = &input[raw_string_token.span.start()..raw_string_token.span.end()];

        assert!(
            raw_string_content.contains("more code"),
            "RawString should contain 'more code' but got: '{}'",
            raw_string_content
        );
        assert!(
            raw_string_content.contains("rof but should not close"),
            "RawString should contain the comment with 'rof' but got: '{}'",
            raw_string_content
        );
    }

    #[test]
    fn test_nested_for_with_rof_in_comments() {
        // Test nested FOR blocks with "rof" mentions in comments
        let input = "for OUTER\n  outer code\n  for INNER ; comment with rof keyword\n    inner code ; another rof mention\n  rof ; closes inner\n  more outer ; yet another rof\nrof ; closes outer";

        // Should properly handle nested FOR blocks despite "rof" appearing in comments
        // The outer RawString should contain both the nested FOR...ROF and all the comments
        let tokens_raw = tokenize_raw(input);
        let raw_string_token = tokens_raw
            .iter()
            .find(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let raw_string_content = &input[raw_string_token.span.start()..raw_string_token.span.end()];

        assert!(
            raw_string_content.contains("more outer"),
            "RawString should contain content after nested block but got: '{}'",
            raw_string_content
        );
        assert!(
            raw_string_content.contains("inner code"),
            "RawString should contain nested FOR content but got: '{}'",
            raw_string_content
        );
    }

    snapshot_warrior!(aeka);
    snapshot_warrior!(flashpaper);
    snapshot_warrior!(pspace);
    snapshot_warrior!(rave);
    snapshot_warrior!(test_eval);
    snapshot_warrior!(validate);

    #[test]
    fn test_for_rof_cursor_positioning_debug() {
        // Simple FOR/ROF case that should produce: FOR, IDENT, NEWLINE, RAWSTRING, ROF, NEWLINE
        let input = "for i\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        // Debug output to see exactly what we get
        println!("Input: {:?}", input);
        println!("Expected: [For, Whitespace, Ident, Newline, RawString, Rof, Newline]");
        print!("Actual: [");
        for (i, token) in tokens.iter().enumerate() {
            if i > 0 { print!(", "); }
            print!("{:?}", token.kind);
        }
        println!("]");
        
        // Show what each token actually contains
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start as usize;
            let end = token.span.end() as usize;
            let content = &input[start..end];
            println!("Token {}: {:?} = '{}'", i, token.kind, content);
        }
        
        // The key assertion: we should get a ROF token
        let rof_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::Rof).collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");
        
        // Verify the complete expected sequence
        assert_eq!(tokens.len(), 7);
        assert_eq!(tokens[0].kind, PTokenKind::For);
        assert_eq!(tokens[1].kind, PTokenKind::Whitespace); // space between 'for' and 'i'
        assert_eq!(tokens[2].kind, PTokenKind::Ident);      // 'i'
        assert_eq!(tokens[3].kind, PTokenKind::Newline);    // '\n' after 'i'
        assert_eq!(tokens[4].kind, PTokenKind::RawString);  // empty body
        assert_eq!(tokens[5].kind, PTokenKind::Rof);        // 'rof' - THIS IS THE BUG
        assert_eq!(tokens[6].kind, PTokenKind::Newline);    // final '\n'
    }

    #[test]
    fn test_minimal_rof_standalone() {
        // Test that ROF works in isolation to confirm default mode parsing is OK
        let input = "rof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, PTokenKind::Rof);
        assert_eq!(tokens[1].kind, PTokenKind::Newline);
    }

    #[test]
    fn test_exact_normalize_input_debug() {
        // Test the exact same input as the failing normalize test
        let input = "line1 mov 1, 2\n; comment line\nlabel2 equ 42\n\nfor i\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        println!("Full input: {:?}", input);
        println!("All tokens:");
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start as usize;
            let end = token.span.end() as usize;
            let content = &input[start..end];
            println!("  Token {}: {:?} = {:?}", i, token.kind, content);
        }
        
        // Find all ROF tokens
        let rof_tokens: Vec<_> = tokens.iter().enumerate()
            .filter(|(_, t)| t.kind == PTokenKind::Rof)
            .collect();
        println!("ROF tokens found: {}", rof_tokens.len());
        for (i, token) in &rof_tokens {
            let start = token.span.start as usize;
            let end = token.span.end() as usize;
            let content = &input[start..end];
            println!("  ROF token at index {}: {:?}", i, content);
        }
        
        // Check if we have the expected ROF token
        assert!(rof_tokens.len() > 0, "Should find at least one ROF token");
    }

    #[test]
    fn test_for_with_body_content() {
        let input = "for i < 10\n  body content here\n  more body\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        // Should have: FOR, ..., NEWLINE, RAWSTRING, NEWLINE, ROF, NEWLINE
        let rof_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::Rof).collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");
        
        let raw_string_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::RawString).collect();
        assert_eq!(raw_string_tokens.len(), 1, "Should have exactly one RawString token");
        
        // Check that RawString contains the body content
        let raw_string = &raw_string_tokens[0];
        let content = &input[raw_string.span.start as usize..raw_string.span.end() as usize];
        assert!(content.contains("body content here"), "RawString should contain body content");
    }

    #[test]
    fn test_nested_for_rof_blocks() {
        let input = "for outer\n  for inner\n    nested content\n  rof\n  outer content\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        // Should have two FOR tokens but only one ROF (the inner ROF is part of RawString)
        let for_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::For).collect();
        let rof_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::Rof).collect();
        
        assert_eq!(for_tokens.len(), 1, "Should have one FOR token (outer)");
        assert_eq!(rof_tokens.len(), 1, "Should have one ROF token (outer closing)");
    }

    #[test]
    fn test_rof_with_comment() {
        let input = "for condition\nrof ; this is a comment\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        let rof_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::Rof).collect();
        assert_eq!(rof_tokens.len(), 1, "Should detect ROF even with comment");
    }

    #[test]
    fn test_rof_with_whitespace() {
        let input = "for condition\n  rof  \n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        
        let rof_tokens: Vec<_> = tokens.iter().filter(|t| t.kind == PTokenKind::Rof).collect();
        assert_eq!(rof_tokens.len(), 1, "Should detect ROF with leading/trailing whitespace");
    }
}
