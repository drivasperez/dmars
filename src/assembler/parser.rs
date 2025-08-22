use crate::assembler::{
    lexer::{Token, TokenBuf, TokenKind},
    types::{AddressMode, Modifier, Opcode, ParserError},
};

type ParseResult<T> = Result<T, ParserError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Directive<'a> {
    Author(&'a str),
    Date(&'a str),
    Name(&'a str),
    Version(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AstNode<'s> {
    Instruction {
        labels: Vec<&'s str>,
        opcode: Opcode,
        modifier: Option<Modifier>,
        a_field: Field<'s>,
        b_field: Option<Field<'s>>,
    },
    Directive(Directive<'s>),
    Label(&'s str),
    Equ {
        name: &'s str,
        value: Expression<'s>,
    },
    For {
        labels: Vec<&'s str>,
        body: &'s str, // Raw string content between FOR/ROF, count extracted during macro expansion
    },
    Org(Expression<'s>),
    End(Option<Expression<'s>>),
    Assert(Expression<'s>),
    Author(&'s str),
    Date(&'s str),
    Name(&'s str),
    Version(&'s str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field<'s> {
    pub mode: Option<AddressMode>,
    pub expr: Expression<'s>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression<'s> {
    pub tokens: &'s [Token],
}

#[derive(Debug)]
pub struct Parser<'s> {
    tokens: &'s [Token],
    curr: usize,
}

impl<'s> Parser<'s> {
    fn new(tokens: &'s [Token]) -> Self {
        Parser { tokens, curr: 0 }
    }
}

impl<'s> Parser<'s> {
    pub fn parse(buf: &'s TokenBuf<'s>, tokens: &'s [Token]) -> ParseResult<Vec<AstNode<'s>>> {
        let mut parser = Parser::new(tokens);
        let mut output = Vec::new();

        loop {
            // Skip any newlines at the beginning or between statements
            while parser.peek().map(|t| t.kind(buf)) == Some(TokenKind::Newline) {
                parser.next_token();
            }

            let token = match parser.peek() {
                Some(token) => token,
                None => break,
            };

            let kind = token.kind(buf);
            let result = match kind {
                TokenKind::Comment => parser.parse_comment(buf),
                TokenKind::Opcode => parser.parse_instruction(buf),
                TokenKind::Identifier => parser.parse_labeled_statement(buf),
                TokenKind::Equ => parser.parse_equ(buf),
                TokenKind::Org => parser.parse_org(buf),
                TokenKind::End => parser.parse_end(buf),
                TokenKind::Assert => parser.parse_assert(buf),
                TokenKind::For => parser.parse_for(buf),
                _ => return Err(ParserError::UnexpectedToken(token.value(buf).to_string())),
            }?;

            if let Some(node) = result {
                output.push(node);
            }

            // After parsing a statement, expect either newline or end of input
            match parser.peek() {
                None => break, // End of input is fine
                Some(token) if token.kind(buf) == TokenKind::Newline => {
                    // Newline is expected, continue to next iteration to consume it
                    continue;
                }
                Some(token) => {
                    // Unexpected token - should be newline or end of input
                    return Err(ParserError::UnexpectedToken(token.value(buf).to_string()));
                }
            }
        }

        Ok(output)
    }

    pub fn parse_comment(&mut self, buf: &'s TokenBuf<'s>) -> ParseResult<Option<AstNode<'s>>> {
        let token = self.expect_token(buf, &[TokenKind::Comment])?;
        let comment = token.value(&buf).trim_start();
        // TODO: I guess handle other whitespace
        let (cmd, rest) = comment.split_once(' ').unwrap_or((comment, ""));

        let node = match cmd {
            cmd if cmd.eq_ignore_ascii_case("NAME") => {
                let comment = rest.trim();
                AstNode::Name(comment)
            }
            cmd if cmd.eq_ignore_ascii_case("AUTHOR") => {
                let author = rest.trim();
                AstNode::Author(author)
            }
            cmd if cmd.eq_ignore_ascii_case("DATE") => {
                let license = rest.trim();
                AstNode::Date(license)
            }
            cmd if cmd.eq_ignore_ascii_case("VERSION") => {
                let version = rest.trim();
                AstNode::Version(version)
            }
            _ => return Ok(None),
        };

        Ok(Some(node))
    }

    fn parse_instruction(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        // This method now only handles instructions without labels
        let opcode_s = self.expect_token(buf, &[TokenKind::Opcode])?.value(buf);
        let opcode = Opcode::from_token_value(opcode_s);
        let modifier = self.parse_modifier(buf).ok();

        let a_field = self.parse_field(buf, &[TokenKind::Comma, TokenKind::Newline])?;

        // Parse optional comma and B field
        let b_field = if self.peek().map(|t| t.kind(buf)) == Some(TokenKind::Comma) {
            self.expect_token(buf, &[TokenKind::Comma])?; // consume comma
            Some(self.parse_field(buf, &[TokenKind::Newline])?)
        } else {
            None
        };

        let instruction = AstNode::Instruction {
            labels: Vec::new(),
            opcode,
            modifier,
            a_field,
            b_field,
        };

        Ok(Some(instruction))
    }

    fn parse_labeled_statement(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        let mut labels = Vec::new();

        // Collect all consecutive labels
        while let Some(token) = self.peek() {
            if token.kind(buf) == TokenKind::Identifier {
                let label_token = self.next_token().unwrap();
                labels.push(label_token.value(buf));
            } else {
                break;
            }
        }

        // Check what follows the labels
        match self.peek() {
            Some(token) if token.kind(buf) == TokenKind::Opcode => {
                // Labels followed by instruction
                let opcode_s = self.expect_token(buf, &[TokenKind::Opcode])?.value(buf);
                let opcode = Opcode::from_token_value(opcode_s);
                let modifier = self.parse_modifier(buf).ok();

                let a_field = self.parse_field(buf, &[TokenKind::Comma, TokenKind::Newline])?;

                // Parse optional comma and B field
                let b_field = if self.peek().map(|t| t.kind(buf)) == Some(TokenKind::Comma) {
                    self.expect_token(buf, &[TokenKind::Comma])?; // consume comma
                    Some(self.parse_field(buf, &[TokenKind::Newline])?)
                } else {
                    None
                };

                let instruction = AstNode::Instruction {
                    labels,
                    opcode,
                    modifier,
                    a_field,
                    b_field,
                };

                Ok(Some(instruction))
            }
            Some(token) if token.kind(buf) == TokenKind::Equ => {
                // Labels followed by EQU
                self.expect_token(buf, &[TokenKind::Equ])?; // consume EQU token
                let value =
                    self.parse_expression(buf, &[TokenKind::Newline, TokenKind::Comment])?;

                // For now, just use the first label as the EQU name
                if let Some(name) = labels.first() {
                    Ok(Some(AstNode::Equ { name, value }))
                } else {
                    Err(ParserError::UnexpectedToken(
                        "EQU without label".to_string(),
                    ))
                }
            }
            Some(token) if token.kind(buf) == TokenKind::For => {
                // Labels followed by FOR
                self.parse_for_with_labels(buf, labels)
            }
            _ => {
                // Standalone labels - for now just take the last one as a Label node
                if let Some(last_label) = labels.last() {
                    Ok(Some(AstNode::Label(last_label)))
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn parse_equ(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        // EQU without labels (shouldn't happen in valid redcode, but handle it)
        self.expect_token(buf, &[TokenKind::Equ])?;
        let value = self.parse_expression(buf, &[TokenKind::Newline, TokenKind::Comment])?;

        // This creates an anonymous EQU - probably an error in practice
        Ok(Some(AstNode::Equ { name: "", value }))
    }

    fn parse_org(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        self.expect_token(buf, &[TokenKind::Org])?;
        let addr = self.parse_expression(buf, &[TokenKind::Newline, TokenKind::Comment])?;
        Ok(Some(AstNode::Org(addr)))
    }

    fn parse_end(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        self.expect_token(buf, &[TokenKind::End])?;

        // END can optionally have an expression for start address
        let start_addr =
            if self.peek().is_some() && self.peek().unwrap().kind(buf) != TokenKind::Newline {
                Some(self.parse_expression(buf, &[TokenKind::Newline, TokenKind::Comment])?)
            } else {
                None
            };

        Ok(Some(AstNode::End(start_addr)))
    }

    fn parse_assert(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        self.expect_token(buf, &[TokenKind::Assert])?;
        let expr = self.parse_expression(buf, &[TokenKind::Newline, TokenKind::Comment])?;
        Ok(Some(AstNode::Assert(expr)))
    }

    fn parse_for(&mut self, buf: &'s TokenBuf) -> ParseResult<Option<AstNode<'s>>> {
        // FOR without labels
        self.parse_for_with_labels(buf, Vec::new())
    }

    fn parse_for_with_labels(
        &mut self,
        buf: &'s TokenBuf,
        labels: Vec<&'s str>,
    ) -> ParseResult<Option<AstNode<'s>>> {
        let for_token = self.expect_token(buf, &[TokenKind::For])?;

        // The FOR token now contains the entire FOR/ROF block from the lexer
        // Extract just the body content (between FOR line and ROF line)
        let body = self.extract_for_body_content(for_token, buf)?;

        Ok(Some(AstNode::For { labels, body }))
    }

    fn extract_for_body_content(
        &self,
        for_token: Token,
        buf: &'s TokenBuf,
    ) -> ParseResult<&'s str> {
        let full_content = for_token.value(buf);

        // Find the first newline (end of the FOR line)
        let body_start = if let Some(first_newline) = full_content.find('\n') {
            first_newline + 1 // Start after the newline
        } else {
            // No newline found, so no body content
            return Ok("");
        };

        // Find the last occurrence of "ROF" (could be "rof" too)
        let body_end = if let Some(rof_pos) = full_content
            .rfind("ROF")
            .or_else(|| full_content.rfind("rof"))
        {
            // Find the start of the line containing ROF
            let rof_line_start = full_content[..rof_pos]
                .rfind('\n')
                .map(|pos| pos + 1)
                .unwrap_or(0);
            rof_line_start
        } else {
            // No ROF found, include everything after the FOR line
            full_content.len()
        };

        // Extract the body content
        if body_start < body_end {
            let body_content = &full_content[body_start..body_end];
            // Remove trailing whitespace/newlines
            Ok(body_content.trim_end())
        } else {
            Ok("")
        }
    }

    fn parse_field(
        &mut self,
        buf: &'s TokenBuf,
        terminators: &[TokenKind],
    ) -> ParseResult<Field<'s>> {
        let mode = self.parse_address_mode(buf).ok();
        let expr = self.parse_expression(buf, terminators)?;
        Ok(Field { mode, expr })
    }

    fn parse_expression(
        &mut self,
        buf: &'s TokenBuf,
        terminators: &[TokenKind],
    ) -> ParseResult<Expression<'s>> {
        let start = self.curr;

        // Ensure we have at least one token to start with
        if self.peek().is_none() {
            return Err(ParserError::UnexpectedEof);
        }

        // Consume tokens until we hit a terminator or EOF
        while let Some(token) = self.peek() {
            let kind = token.kind(buf);

            // Stop if we encounter any of the terminating tokens
            if terminators.contains(&kind) {
                break;
            }

            self.next_token().unwrap();
        }

        let slice = &self.tokens[start..self.curr];

        // Ensure we consumed at least one token
        if slice.is_empty() {
            return Err(ParserError::UnexpectedEof);
        }

        let expr = Expression { tokens: slice };

        Ok(expr)
    }

    fn parse_address_mode(&mut self, buf: &TokenBuf) -> ParseResult<AddressMode> {
        let token = self.peek().ok_or(ParserError::UnexpectedEof)?;

        // #       immediate
        // $       direct
        // @       indirect using B-field
        // <       predecrement indirect using B-field
        // >       postincrement indirect using B-field
        // *       indirect using A-field
        // {       predecrement indirect using A-field
        // }       postincrement indirect using A-field
        let address_mode = match token.kind(buf) {
            TokenKind::Hash => AddressMode::Immediate,
            TokenKind::Dollar => AddressMode::Direct,
            TokenKind::At => AddressMode::IndirectB,
            TokenKind::LeftAngle => AddressMode::PreDecrIndirectB,
            TokenKind::RightAngle => AddressMode::PostIncrIndirectB,
            TokenKind::Star => AddressMode::IndirectA,
            TokenKind::LeftCurly => AddressMode::PreDecrIndirectA,
            TokenKind::RightCurly => AddressMode::PostIncrIndirectA,
            _ => return Err(ParserError::UnexpectedToken(token.value(buf).to_string())),
        };

        self.next_token()
            .expect("Peeked so we know there's a token");
        Ok(address_mode)
    }

    pub fn parse_modifier(&mut self, buf: &TokenBuf) -> ParseResult<Modifier> {
        // Peek first to see if there's a modifier token
        let token = self.peek().ok_or(ParserError::UnexpectedEof)?;

        let modifier = match token.kind(buf) {
            TokenKind::DotA => Modifier::A,
            TokenKind::DotB => Modifier::B,
            TokenKind::DotAB => Modifier::AB,
            TokenKind::DotBA => Modifier::BA,
            TokenKind::DotF => Modifier::F,
            TokenKind::DotX => Modifier::X,
            TokenKind::DotI => Modifier::I,
            _ => return Err(ParserError::UnexpectedToken(token.value(buf).to_string())),
        };

        // Only consume the token if we found a valid modifier
        self.next_token();
        Ok(modifier)
    }

    pub fn expect_token(&mut self, buf: &TokenBuf, kinds: &[TokenKind]) -> ParseResult<Token> {
        let token = self.next_token().ok_or(ParserError::UnexpectedEof)?;
        for &kind in kinds {
            if token.kind(buf) == kind {
                return Ok(token);
            }
        }
        Err(ParserError::UnexpectedToken(
            buf.show_token(token).to_string(),
        ))
    }

    pub fn peek(&self) -> Option<Token> {
        self.tokens.get(self.curr).cloned()
    }

    pub fn next_token(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.curr).cloned();
        self.curr += 1;
        token
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembler::lexer::Lexer;
    // Note: These imports are available for future test expansions

    fn test_parse_succeeds(source: &str) {
        let tokens_buf = Lexer::lex(source).unwrap();
        let tokens = tokens_buf.tokens();
        let result = Parser::parse(&tokens_buf, tokens);
        assert!(
            result.is_ok(),
            "Failed to parse: {} - Error: {:?}",
            source,
            result.err()
        );
    }

    fn test_parse_fails(source: &str) {
        let tokens_buf = Lexer::lex(source).unwrap();
        let tokens = tokens_buf.tokens();
        let result = Parser::parse(&tokens_buf, tokens);
        assert!(result.is_err(), "Expected parse failure for: {}", source);
    }

    #[test]
    fn test_basic_instructions() {
        test_parse_succeeds("mov 0, 1");
        test_parse_succeeds("loop mov 0, 1");
        test_parse_succeeds("start\nloop mov 0, 1");
        test_parse_succeeds("mov.ab 0, 1");
        test_parse_succeeds("jmp 0");
        test_parse_succeeds("mov #0, $1");
    }

    #[test]
    fn test_all_opcodes() {
        let opcodes = [
            "dat", "mov", "add", "sub", "mul", "div", "mod", "jmp", "jmz", "jmn", "djn", "spl",
            "slt", "cmp", "seq", "sne", "nop", "ldp", "stp",
        ];

        for opcode_str in opcodes {
            test_parse_succeeds(&format!("{} 0", opcode_str));
        }
    }

    #[test]
    fn test_opcode_case_insensitive() {
        test_parse_succeeds("MOV 0, 1");
        test_parse_succeeds("mov 0, 1");
        test_parse_succeeds("MoV 0, 1");
        test_parse_succeeds("mOv 0, 1");
    }

    #[test]
    fn test_pseudo_opcodes() {
        test_parse_succeeds("MAXLEN equ 100");
        test_parse_succeeds("org 0");
        test_parse_succeeds("end");
        test_parse_succeeds("end main");
    }

    #[test]
    fn test_comment_directives() {
        test_parse_succeeds(";name Test Warrior");
        test_parse_succeeds(";author John Doe");
        test_parse_succeeds(";date 2023");
        test_parse_succeeds(";version 1.0");
    }

    #[test]
    fn test_integration_examples() {
        // Classic imp from redcode reference
        test_parse_succeeds("imp mov imp, imp + 1");

        // Simple dwarf program
        let source = r#"
            start mov 0, 2
            loop  add #4, 3
                  mov 2, @2
                  jmp loop
        "#;
        test_parse_succeeds(source);
    }

    #[test]
    fn test_error_cases() {
        test_parse_fails("xyz 0, 1"); // Invalid opcode
        test_parse_fails("mov"); // Missing operand
    }

    #[test]
    fn test_stringization_tokenization() {
        // Test that & is now properly tokenized
        let tokens_buf = Lexer::lex("imp&N").unwrap();
        let tokens = tokens_buf.tokens();

        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].kind(&tokens_buf), TokenKind::Identifier);
        assert_eq!(tokens[0].value(&tokens_buf), "imp");
        assert_eq!(tokens[1].kind(&tokens_buf), TokenKind::Ampersand);
        assert_eq!(tokens[1].value(&tokens_buf), "&");
        assert_eq!(tokens[2].kind(&tokens_buf), TokenKind::Identifier);
        assert_eq!(tokens[2].value(&tokens_buf), "N");
    }

    #[test]
    fn test_stringization_in_expressions() {
        // Test that & works in expressions within instructions
        test_parse_succeeds("mov imp&N, 0");
        test_parse_succeeds("jmp start&counter");

        // Test multiple stringizations
        test_parse_succeeds("mov imp&N&suffix, target&N");
    }

    #[test]
    fn test_assert_tokenization() {
        // Test how assert statements are tokenized
        let tokens_buf = Lexer::lex(";assert   CORESIZE == 8000").unwrap();
        let tokens = tokens_buf.tokens();

        println!(
            "Tokens: {:?}",
            tokens
                .iter()
                .map(|t| (t.kind(&tokens_buf), t.value(&tokens_buf)))
                .collect::<Vec<_>>()
        );

        // Should have Assert token
        assert_eq!(tokens[0].kind(&tokens_buf), TokenKind::Assert);
        assert_eq!(tokens[0].value(&tokens_buf), ";assert");
    }

    #[test]
    fn test_assert_parsing() {
        // Test that assert statements parse correctly
        test_parse_succeeds(";assert 1");
        test_parse_succeeds(";assert CORESIZE == 8000");
        test_parse_succeeds(";assert 2 + 2 == 4");
    }

    #[test]
    fn test_for_rof_parsing() {
        // Test unlabeled FOR
        test_parse_succeeds("for 5\ndat 0,0\nrof");

        // Test single label
        test_parse_succeeds("cnt for 65\ndat 0,0\nrof");

        // Test multiple labels on same line
        test_parse_succeeds("label1 label2 for 3\nmov 0,1\nrof");

        // Test multiple labels on different lines
        test_parse_succeeds("label1\nlabel2\nfor 2\nnop\nrof");
    }

    #[test]
    fn test_for_rof_error_cases() {
        // Test missing ROF
        test_parse_fails("for 5\ndat 0,0");

        // Test empty FOR body
        test_parse_succeeds("for 1\nrof");
    }

    #[test]
    fn test_warrior_files_snapshot() {
        use std::fs;

        // Get all .red files from the warriors directory
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");
        let mut warrior_files: Vec<_> = fs::read_dir(&warriors_dir)
            .expect("Warriors directory should exist")
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let path = entry.path();
                if path.extension()? == "red" {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();

        // Sort for consistent ordering
        warrior_files.sort();

        for warrior_file in warrior_files {
            let filename = warrior_file.file_name().unwrap().to_string_lossy();
            let content =
                fs::read_to_string(&warrior_file).expect("Should be able to read warrior file");

            println!("Testing warrior: {}", filename);

            // Try to parse the warrior file
            let snapshot_name = format!("warrior_{}", filename.replace('.', "_"));

            match Lexer::lex(&content) {
                Ok(tokens_buf) => {
                    let tokens = tokens_buf.tokens();
                    let result = Parser::parse(&tokens_buf, tokens);

                    match result {
                        Ok(ast) => {
                            insta::assert_debug_snapshot!(snapshot_name, ast);
                        }
                        Err(err) => {
                            // For files that fail to parse, snapshot the error
                            let error_snapshot_name = format!("{}_parse_error", snapshot_name);
                            insta::assert_debug_snapshot!(error_snapshot_name, err);
                        }
                    }
                }
                Err(lex_err) => {
                    // For files that fail to lex, snapshot the lexing error
                    let error_snapshot_name = format!("{}_lex_error", snapshot_name);
                    insta::assert_debug_snapshot!(error_snapshot_name, lex_err);
                }
            }
        }
    }
}
