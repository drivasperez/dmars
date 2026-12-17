use super::error::PreprocessorError;
use crate::asm::cursor::Cursor;
use crate::asm::types::Span;

#[derive(Debug, Clone, Copy)]
enum LineEvent {
    Comment(usize), // Position of ';'
    For(usize),     // Position of 'for' keyword
    Rof(usize),     // Position of 'rof' keyword
}

impl LineEvent {
    fn pos(&self) -> usize {
        match self {
            LineEvent::Comment(pos) | LineEvent::For(pos) | LineEvent::Rof(pos) => *pos,
        }
    }
}

fn find_next_line_event(search: &[u8]) -> Option<LineEvent> {
    // Find comment
    let comment_pos = memchr::memchr(b';', search).map(LineEvent::Comment);

    // Find 'for' keyword after optional label: [label] FOR <expression>
    let mut for_pos = None;
    let mut pos = 0;
    // Skip leading whitespace
    while pos < search.len() && (search[pos] == b' ' || search[pos] == b'\t') {
        pos += 1;
    }
    // Check if FOR appears immediately
    if pos < search.len() && at_kw_ci(search, pos, b"for") {
        for_pos = Some(LineEvent::For(pos));
    } else if pos < search.len() {
        // Skip optional identifier (label)
        while pos < search.len() && is_ident_ascii(search[pos]) {
            pos += 1;
        }
        // Skip whitespace after identifier
        while pos < search.len() && (search[pos] == b' ' || search[pos] == b'\t') {
            pos += 1;
        }
        // Check for FOR after label + whitespace
        if pos < search.len() && at_kw_ci(search, pos, b"for") {
            for_pos = Some(LineEvent::For(pos));
        }
    }

    // Find 'rof' keyword at start of line (after optional whitespace only)
    let mut rof_pos = None;
    let mut pos = 0;
    // Skip leading whitespace
    while pos < search.len() && (search[pos] == b' ' || search[pos] == b'\t') {
        pos += 1;
    }
    if pos < search.len() && at_kw_ci(search, pos, b"rof") {
        rof_pos = Some(LineEvent::Rof(pos));
    }

    // Return the event with minimum position
    [comment_pos, for_pos, rof_pos]
        .into_iter()
        .flatten()
        .min_by_key(|event| event.pos())
}

#[inline]
fn is_ident_ascii(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn ascii_eq_ci(a: u8, b: u8) -> bool {
    a.eq_ignore_ascii_case(&b)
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
    end == bytes.len() || !is_ident_ascii(bytes[end])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PTokenKind {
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
    pub span: Span,
    pub kind: PTokenKind,
}

impl PToken {
    pub fn show(&self, s: &str) -> String {
        format!(
            "{:?}: '{}'",
            self.kind,
            &s[self.span.start()..self.span.end()]
        )
    }

    pub fn kind(&self) -> PTokenKind {
        self.kind
    }

    pub fn span(&self) -> &Span {
        &self.span
    }

    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.span.start()..self.span.end()]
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
    token_start: usize,
}

type LexResult<T> = Result<T, PreprocessorError>;

impl<'s> Lexer<'s> {
    pub fn new(input: &'s str) -> Self {
        Lexer {
            cursor: Cursor::new(input),
            output: Vec::new(),
            mode: LexerMode::Default,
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
            None => Ok(None),
            Some(_) => match self.mode {
                LexerMode::ParsingEquDefn => self.lex_equ_definition().map(Some),
                LexerMode::ParsingForExpression => self.lex_for_expression().map(Some),
                LexerMode::ParsingForBody => self.lex_for_body().map(Some),
                LexerMode::Default => self.lex_token_default().map(Some),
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
                _ => return Err(PreprocessorError::UnexpectedChar('\r')),
            },
            other => return Err(PreprocessorError::UnexpectedChar(other as char)),
        }

        Ok(())
    }

    fn skip_whitespace(&mut self) -> LexResult<()> {
        while let Some(b) = self.peek() {
            // Match C's isspace() minus line terminators (handled separately
            // by lex_newline): tab, space, vertical tab, form feed. pmars
            // uses isspace() throughout, so `\v` and `\f` are invisible
            // whitespace to it — dmars needs to agree or we diverge on
            // any warrior with a stray form-feed on a line.
            if b == b' ' || b == b'\t' || b == 0x0b || b == 0x0c {
                self.bump();
            } else {
                break;
            }
        }

        // Update token_start to exclude the skipped whitespace from the next token
        self.token_start = self.cursor.pos();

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
                // Comment terminates the expression but does not itself
                // consume the newline. Stay in ParsingForExpression so
                // the following `\n` still hits the newline arm above —
                // that arm emits a Newline token (which `normalize`
                // relies on for line segmentation) *and* transitions to
                // ParsingForBody. Without the Newline token the FOR
                // header and body RawString end up on the same logical
                // line and block_builder's body_span collapses to zero.
                return self.lex_comment();
            }
            None => {
                // EOF - shouldn't happen but handle gracefully
                self.mode = LexerMode::Default;
                return Ok(());
            }
            _ => {}
        }

        self.lex_token_default()
    }

    fn lex_token_default(&mut self) -> LexResult<()> {
        // This contains the main token dispatch logic from lex_once()
        match self.peek().unwrap() {
            b' ' | b'\t' | 0x0b | 0x0c => self.skip_whitespace(),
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
            // `$`, `{`, `}` are addressing-mode sigils in ICWS'94 — lexed as
            // one-char Op, disambiguated from operators by position (caller
            // inspects the first token of an operand).
            b'+' | b'-' | b'*' | b'/' | b'%' | b'$' | b'{' | b'}' => self.lex_one_char_op(),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.lex_ident(),
            b if b.is_ascii_digit() => self.lex_number(),
            _ => {
                // Tolerate unknown characters by skipping to end of
                // line. pmars stops at `END` and ignores everything
                // after, including signature blocks ("--\nPlanar
                // Remove \".gov\"...") that contain non-Redcode
                // punctuation. Doing the same on a per-line basis lets
                // those warriors round-trip; truly malformed code
                // still surfaces as expression errors downstream.
                self.advance_to_newline_or_eof();
                Ok(())
            }
        }
    }

    fn lex_for_body(&mut self) -> LexResult<()> {
        let mut for_nesting_level = 1;
        let mut curr = self.cursor.pos();
        let bytes_len = self.cursor.bytes().len();
        let _initial_pos = self.cursor.pos();

        loop {
            if curr >= bytes_len {
                return Err(PreprocessorError::UnterminatedFor);
            }

            let search = &self.cursor.bytes()[curr..];
            let eof_dist = bytes_len - curr;

            let end_of_current_line = memchr::memchr2(b'\n', b'\r', search);
            let start_of_next_line = end_of_current_line
                .map(|pos| match search[pos] {
                    b'\n' => pos + 1,
                    // CRLF consumes both bytes; a bare CR at EOF (or
                    // anywhere not followed by LF) consumes only itself
                    // — lex_newline will reject the bare CR when it
                    // reaches it, but we must not OOB the slice here.
                    b'\r' if search.get(pos + 1) == Some(&b'\n') => pos + 2,
                    b'\r' => pos + 1,
                    _ => unreachable!(),
                })
                .unwrap_or(eof_dist);

            match find_next_line_event(&search[..start_of_next_line]) {
                Some(LineEvent::Comment(_)) => {
                    // Skip to end of line (comment extends to newline)
                    curr += start_of_next_line;
                }
                Some(LineEvent::For(_)) => {
                    for_nesting_level += 1;
                    curr += start_of_next_line;
                }
                Some(LineEvent::Rof(_)) => {
                    for_nesting_level -= 1;
                    if for_nesting_level == 0 {
                        // Found the terminating ROF
                        // The RawString should include everything from the initial cursor position
                        // up to (but not including) the line containing the terminating ROF

                        // curr points to the start of the current line
                        // We want to include everything up to the newline before this ROF line
                        let line_ending_start = if curr >= 2
                            && self.cursor.bytes()[curr - 2] == b'\r'
                            && self.cursor.bytes()[curr - 1] == b'\n'
                        {
                            curr - 2 // CRLF case
                        } else if curr >= 1 && self.cursor.bytes()[curr - 1] == b'\n' {
                            curr - 1 // LF case
                        } else {
                            curr // No line ending (edge case)
                        };

                        let body_length = if line_ending_start >= self.cursor.pos() {
                            line_ending_start - self.cursor.pos()
                        } else {
                            0 // Handle underflow case
                        };

                        if body_length > 0 {
                            self.cursor.advance(body_length);
                            self.add_token(PTokenKind::RawString);
                        } else {
                            // Empty body - still emit RawString for consistency
                            self.add_token(PTokenKind::RawString);
                        }

                        // Position cursor at the line ending so it gets tokenized normally
                        self.cursor.set_pos(line_ending_start);
                        self.mode = LexerMode::Default;
                        break;
                    } else {
                        curr += start_of_next_line;
                    }
                }
                None => {
                    // No interesting events on this line, skip to end
                    curr += start_of_next_line;
                }
            }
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
        std::fs::read_to_string(warrior_path).unwrap()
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

        // Verify we get the expected structure (without whitespace tokens):
        // For, Ident, Newline, RawString, Newline, Rof, Ident
        assert_eq!(tokens.len(), 7);
        assert_eq!(tokens[0].kind, PTokenKind::For);
        assert_eq!(tokens[1].kind, PTokenKind::Ident); // 'A'
        assert_eq!(tokens[2].kind, PTokenKind::Newline);
        assert_eq!(tokens[3].kind, PTokenKind::RawString); // The entire nested body
        assert_eq!(tokens[4].kind, PTokenKind::Newline); // Separator newline
        assert_eq!(tokens[5].kind, PTokenKind::Rof);
        assert_eq!(tokens[6].kind, PTokenKind::Ident); // 'A'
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
        // Simple FOR/ROF case that should produce: FOR, Whitespace, IDENT, NEWLINE, RAWSTRING, NEWLINE, ROF, NEWLINE
        let input = "for i\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Debug output to see exactly what we get
        println!("Input: {:?}", input);
        println!("Expected: [For, Whitespace, Ident, Newline, RawString, Newline, Rof, Newline]");
        print!("Actual: [");
        for (i, token) in tokens.iter().enumerate() {
            if i > 0 {
                print!(", ");
            }
            print!("{:?}", token.kind);
        }
        println!("]");

        // Show what each token actually contains
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start as usize;
            let end = token.span.end();
            let content = &input[start..end];
            println!("Token {}: {:?} = '{}'", i, token.kind, content);
        }

        // The key assertion: we should get a ROF token
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");

        // Verify the complete expected sequence (now with 8 tokens due to extra Newline)
        assert_eq!(tokens.len(), 7);
        assert_eq!(tokens[0].kind, PTokenKind::For);
        assert_eq!(tokens[1].kind, PTokenKind::Ident); // 'i'
        assert_eq!(tokens[2].kind, PTokenKind::Newline); // '\n' after 'i'
        assert_eq!(tokens[3].kind, PTokenKind::RawString); // empty body
        assert_eq!(tokens[4].kind, PTokenKind::Newline); // '\n' separator
        assert_eq!(tokens[5].kind, PTokenKind::Rof); // 'rof' - NOW SEPARATE
        assert_eq!(tokens[6].kind, PTokenKind::Newline); // final '\n'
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
            let end = token.span.end();
            let content = &input[start..end];
            println!("  Token {}: {:?} = {:?}", i, token.kind, content);
        }

        // Find all ROF tokens
        let rof_tokens: Vec<_> = tokens
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == PTokenKind::Rof)
            .collect();
        println!("ROF tokens found: {}", rof_tokens.len());
        for (i, token) in &rof_tokens {
            let start = token.span.start as usize;
            let end = token.span.end();
            let content = &input[start..end];
            println!("  ROF token at index {}: {:?}", i, content);
        }

        // Check if we have the expected ROF token
        assert!(!rof_tokens.is_empty(), "Should find at least one ROF token");
    }

    #[test]
    fn test_for_with_body_content() {
        let input = "for i < 10\n  body content here\n  more body\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = dbg!(lexer.tokens());

        // Should have: FOR, ..., NEWLINE, RAWSTRING, NEWLINE, ROF, NEWLINE
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");

        let raw_string_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::RawString)
            .collect();
        assert_eq!(
            raw_string_tokens.len(),
            1,
            "Should have exactly one RawString token"
        );

        // Check that RawString contains the body content
        let raw_string = &raw_string_tokens[0];
        let content = &input[raw_string.span.start as usize..raw_string.span.end() as usize];
        assert!(
            content.contains("body content here"),
            "RawString should contain body content"
        );
    }

    #[test]
    fn test_nested_for_rof_blocks() {
        let input = "for outer\n  for inner\n    nested content\n  rof\n  outer content\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Should have two FOR tokens but only one ROF (the inner ROF is part of RawString)
        let for_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::For)
            .collect();
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();

        assert_eq!(for_tokens.len(), 1, "Should have one FOR token (outer)");
        assert_eq!(
            rof_tokens.len(),
            1,
            "Should have one ROF token (outer closing)"
        );
    }

    #[test]
    fn test_rof_with_comment() {
        let input = "for condition\nrof ; this is a comment\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should detect ROF even with comment");
    }

    #[test]
    fn test_rof_with_whitespace() {
        let input = "for condition\n  rof  \n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            1,
            "Should detect ROF with leading/trailing whitespace"
        );
    }

    #[test]
    fn test_for_rof_rawstring_boundaries_lf() {
        // Test that RawString content excludes trailing LF newline
        let input = "for i\nbody content\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Should produce: [For, Whitespace, Ident, Newline, RawString("body content"), Newline, Rof, Newline]
        let raw_string_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::RawString)
            .collect();
        assert_eq!(
            raw_string_tokens.len(),
            1,
            "Should have exactly one RawString"
        );

        let raw_string = raw_string_tokens[0];
        let content = &input[raw_string.span.start()..raw_string.span.end()];
        assert_eq!(
            content, "body content",
            "RawString should exclude trailing newline"
        );

        // Verify ROF token exists and is separate from RawString
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");

        // Verify there's a newline token between RawString and ROF
        let raw_string_pos = tokens
            .iter()
            .position(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let rof_pos = tokens
            .iter()
            .position(|t| t.kind == PTokenKind::Rof)
            .unwrap();

        // There should be exactly one newline token between RawString and ROF
        let between_tokens = &tokens[raw_string_pos + 1..rof_pos];
        let newline_count = between_tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Newline)
            .count();
        assert_eq!(
            newline_count, 1,
            "Should have exactly one newline between RawString and ROF"
        );
    }

    #[test]
    fn test_for_rof_rawstring_boundaries_crlf() {
        // Test that RawString content excludes trailing CRLF newline
        let input = "for i\r\nbody content\r\nrof\r\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Should produce: [For, Whitespace, Ident, Newline, RawString("body content"), Newline, Rof, Newline]
        let raw_string_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::RawString)
            .collect();
        assert_eq!(
            raw_string_tokens.len(),
            1,
            "Should have exactly one RawString"
        );

        let raw_string = raw_string_tokens[0];
        let content = &input[raw_string.span.start()..raw_string.span.end()];
        assert_eq!(
            content, "body content",
            "RawString should exclude trailing CRLF"
        );

        // Verify ROF token exists and is separate
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");

        // Verify newline separation
        let raw_string_pos = tokens
            .iter()
            .position(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let rof_pos = tokens
            .iter()
            .position(|t| t.kind == PTokenKind::Rof)
            .unwrap();

        let between_tokens = &tokens[raw_string_pos + 1..rof_pos];
        let newline_count = between_tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Newline)
            .count();
        assert_eq!(
            newline_count, 1,
            "Should have exactly one newline between RawString and ROF"
        );
    }

    #[test]
    fn test_nested_for_rof_aeka_reproduction() {
        // Reproduce the exact issue from aeka.red lines 88-92
        let input = "who         for     3\ncnt         for     (imp_prc&who)/2\n            jmp     imp_A_fld,imp_B_fld\n            rof\n            rof\n";

        println!("Testing nested FOR/ROF from aeka.red:");
        println!("Input: {:?}", input);

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Debug: print all tokens
        println!("Generated tokens:");
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start();
            let end = token.span.end();
            println!(
                "  Token {}: {:?} span {}..{} = {:?}",
                i,
                token.kind,
                start,
                end,
                &input[start..end]
            );
        }

        // Expected: Only ONE ROF token at the end (the outer ROF)
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();

        // Expected: One RawString token containing the nested FOR/ROF body
        let raw_string_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::RawString)
            .collect();

        assert_eq!(
            raw_string_tokens.len(),
            1,
            "Should have exactly one RawString token containing the FOR body"
        );

        let raw_string_content =
            &input[raw_string_tokens[0].span.start()..raw_string_tokens[0].span.end()];
        println!("RawString content: {:?}", raw_string_content);

        // The RawString should contain the nested FOR/ROF structure
        assert!(
            raw_string_content.contains("cnt         for     (imp_prc&who)/2"),
            "RawString should contain the nested FOR statement"
        );
        assert!(
            raw_string_content.contains("jmp     imp_A_fld,imp_B_fld"),
            "RawString should contain the jmp instruction"
        );
        assert!(
            raw_string_content.contains("rof"),
            "RawString should contain the inner ROF as text"
        );

        assert_eq!(
            rof_tokens.len(),
            1,
            "Should have exactly one ROF token (the outer one), but found {}: {:?}",
            rof_tokens.len(),
            rof_tokens
                .iter()
                .map(|t| &input[t.span.start()..t.span.end()])
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_whitespace_only_line_should_produce_newline() {
        // This test should FAIL - it demonstrates the bug where whitespace-only lines
        // don't produce newline tokens after whitespace token removal
        let input = "  \t  \n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        println!("Tokens for whitespace-only input {:?}:", input);
        for (i, token) in tokens.iter().enumerate() {
            let start = token.span.start();
            let end = token.span.end();
            println!(
                "  Token {}: {:?} span {}..{} = {:?}",
                i,
                token.kind,
                start,
                end,
                &input[start..end]
            );
        }

        // Should have at least one newline token, even if whitespace tokens are removed
        let newline_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Newline)
            .collect();

        assert_eq!(
            newline_tokens.len(),
            1,
            "Should have exactly one newline token even for whitespace-only input, but got {} tokens total: {:?}",
            tokens.len(),
            tokens
                .iter()
                .map(|t| format!("{:?}", t.kind))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_for_rof_empty_body_lf() {
        // Test empty FOR body with LF line endings
        let input = "for i\nrof\n";
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Should produce: [For, Whitespace, Ident, Newline, RawString(""), Newline, Rof, Newline]
        let raw_string_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::RawString)
            .collect();
        assert_eq!(
            raw_string_tokens.len(),
            1,
            "Should have exactly one RawString even for empty body"
        );

        let raw_string = raw_string_tokens[0];
        let content = &input[raw_string.span.start()..raw_string.span.end()];
        assert_eq!(content, "", "RawString should be empty for empty body");

        // Verify ROF token exists
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(rof_tokens.len(), 1, "Should have exactly one ROF token");
    }

    // ==========================================================================
    // FOR/ROF Edge Case Tests - Documenting Correct Behavior per Redcode Grammar
    // ==========================================================================
    //
    // Per Redcode grammar (doc/redcode.ref lines 172-174):
    //   forrof_stmt :: labels index "for" expression<3> comment "\n"
    //                  statement_list
    //                  "rof" this_string "\n" ;
    //
    // The grammar specifies `"rof" this_string "\n"` where this_string is any
    // characters until newline. This means:
    // - `rof` at line start IS a valid ROF directive
    // - `rof CONDITION` is valid (conditional ROF, as in pspace.red)
    // - `rof arbitrary text` is technically valid per grammar
    //
    // These tests document the current CORRECT behavior.

    #[test]
    fn test_rof_at_line_start_closes_for() {
        // Per grammar: "rof" this_string "\n" is valid ROF
        // Line starting with "rof" (after whitespace) WILL be detected as ROF, closing the FOR
        // This is CORRECT behavior - users should avoid "rof" at line start in comment blocks
        let input = "for 0\n    rof means run of fortune\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // EXPECTED: TWO ROF tokens - "rof means..." closes FOR, then "rof" is standalone
        // The first "rof means..." is valid ROF per grammar (rof + this_string)
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            2,
            "Both 'rof' lines should be detected as ROF directives"
        );
    }

    #[test]
    fn test_for_at_line_start_is_nested_for() {
        // Per grammar: FOR at line start (with optional label) starts nested FOR
        // "for fun" matches [label] FOR pattern where "for" is keyword and "fun" is expression
        // This causes nesting level to increase, requiring matching ROF
        let input = "for 0\n    for fun this is text\nrof\n";

        let mut lexer = Lexer::new(input);
        let result = lexer.lex_to_end();

        // EXPECTED: UnterminatedFor error OR one FOR token with nesting issues
        // "for fun" is detected as nested FOR, incrementing nesting to 2
        // Single ROF only decrements to 1, not closing outer FOR
        assert!(
            result.is_err(),
            "Should error: nested FOR without matching ROF"
        );
    }

    #[test]
    fn test_semicolon_protects_rof_keyword() {
        // When there's a semicolon BEFORE "rof" on the line, comment wins
        // because comments take priority in find_next_line_event (min_by_key)
        let input = "for 0\n    ; rof is safe in a comment\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            1,
            "Only the final 'rof' should be detected"
        );
    }

    #[test]
    fn test_keywords_mid_line_are_safe() {
        // Keywords appearing MID-LINE are not detected
        // This is why pspace.red works: "this is a for/rof block comment"
        let input = "for 0\n    This mentions for and rof in the middle.\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        let for_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::For)
            .collect();
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();

        assert_eq!(for_tokens.len(), 1, "Only outer FOR detected");
        assert_eq!(rof_tokens.len(), 1, "Only final ROF detected");
    }

    #[test]
    fn test_label_rof_not_detected_as_rof() {
        // "label rof" should NOT be recognized as ROF because ROF requires line-start position
        // This should work correctly (unlike the "rof text" case above)
        let input = "for 1\n  body\nlabel rof\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // "label rof" is not detected as ROF because "label" comes first
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            1,
            "Only the final 'rof' should be a ROF token"
        );

        let raw_string = tokens
            .iter()
            .find(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let content = &input[raw_string.span.start()..raw_string.span.end()];
        assert!(
            content.contains("label rof"),
            "ROF with label should be part of body"
        );
    }

    #[test]
    fn test_nonsense_rof_not_detected() {
        // "nonsense rof" is NOT a ROF because "nonsense" comes before "rof"
        let input = "for 1\n  body\nnonsense rof\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            1,
            "Only the final 'rof' should be a ROF token"
        );
    }

    #[test]
    fn test_valid_rof_with_trailing_condition() {
        // "rof CONDITION" is valid per Redcode grammar (line 174: "rof" this_string "\n")
        // In pspace.red: "rof WARRIORS <= 2" is used for conditional compilation
        let input = "for WARRIORS <= 2\n  body\nrof WARRIORS <= 2\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // ROF should be recognized even with trailing conditional
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();
        assert_eq!(
            rof_tokens.len(),
            1,
            "ROF should be recognized with trailing condition"
        );
    }

    #[test]
    fn test_rof_with_comment_vs_condition() {
        // Both patterns should work:
        // 1. "rof ; comment" - traditional comment
        // 2. "rof CONDITION" - conditional (pMARS feature)
        let input_comment = "for 1\n  body\nrof ; this is a comment\n";
        let input_cond = "for ROUNDS > 10\n  body\nrof ROUNDS > 10\n";

        let mut lexer1 = Lexer::new(input_comment);
        lexer1.lex_to_end().unwrap();
        assert_eq!(
            lexer1
                .tokens()
                .iter()
                .filter(|t| t.kind == PTokenKind::Rof)
                .count(),
            1
        );

        let mut lexer2 = Lexer::new(input_cond);
        lexer2.lex_to_end().unwrap();
        assert_eq!(
            lexer2
                .tokens()
                .iter()
                .filter(|t| t.kind == PTokenKind::Rof)
                .count(),
            1
        );
    }

    #[test]
    fn test_deeply_nested_for_three_levels() {
        let input = "for OUTER\n  for MIDDLE\n    for INNER\n      code\n    rof\n  rof\nrof\n";

        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();

        // Only outer FOR and outer ROF should be tokens
        let for_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::For)
            .collect();
        let rof_tokens: Vec<_> = tokens
            .iter()
            .filter(|t| t.kind == PTokenKind::Rof)
            .collect();

        assert_eq!(for_tokens.len(), 1, "Only outer FOR should be a token");
        assert_eq!(rof_tokens.len(), 1, "Only outer ROF should be a token");

        // RawString should contain all nested content
        let raw_string = tokens
            .iter()
            .find(|t| t.kind == PTokenKind::RawString)
            .unwrap();
        let content = &input[raw_string.span.start()..raw_string.span.end()];
        assert!(content.contains("for MIDDLE"));
        assert!(content.contains("for INNER"));
    }
}
