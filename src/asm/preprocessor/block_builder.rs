use crate::{
    asm::{
        preprocessor::{
            error::PreprocessorError,
            lexer::{PToken, PTokenKind},
            normalize::PLine,
        },
        types::Span,
    },
    show::Show,
};

use super::normalize::LineKind;

pub enum Block {
    Code {
        line_idx: u32,
        span: Span,
    },
    Equ {
        name: String,
        body: PToken,
        span: Span,
    },
    For {
        /// Counter variable name declared on the `FOR` line (e.g. the
        /// `cnt` in `cnt for 65`). `None` when the header is just `for N`.
        counter_name: Option<String>,
        /// Any identifiers preceding the counter on the FOR header
        /// (e.g. `sdre` in `sdre fftr for 50`). pmars treats them as
        /// labels that fall through to the FOR's first emitted
        /// instruction.
        leading_labels: Vec<String>,
        count_expr: Vec<PToken>,
        header_span: Span,
        body_span: Span,
    },
}

impl Block {
    pub fn span(&self) -> Span {
        match self {
            Block::Code { span, .. } => *span,
            Block::Equ { span, .. } => *span,
            Block::For {
                header_span,
                body_span,
                ..
            } => header_span.union(body_span),
        }
    }
}

impl Show for Block {
    fn show(&self, f: &mut std::fmt::Formatter<'_>, source: &str) -> std::fmt::Result {
        match self {
            Block::Code { line_idx, span } => {
                write!(
                    f,
                    "[CODE line {line_idx}| span {span}]: {}",
                    &source[span.range()]
                )
            }
            Block::Equ { name, body, span } => {
                write!(
                    f,
                    "[EQU name {name}| span {span}]: {}",
                    &source[body.span.range()]
                )
            }
            Block::For {
                counter_name: _,
                leading_labels: _,
                count_expr: _,
                header_span,
                body_span,
            } => {
                write!(
                    f,
                    "[FOR header {} | span {header_span}]\n{}",
                    &source[header_span.range()],
                    &source[body_span.range()]
                )
            }
        }
    }
}

type BuildBlockResult<T> = Result<T, PreprocessorError>;

struct Parser<'a> {
    tokens: &'a [PToken],
    position: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [PToken]) -> Self {
        Self {
            tokens,
            position: 0,
        }
    }

    fn is_at_end(&self) -> bool {
        self.position >= self.tokens.len()
    }

    fn peek(&self) -> Option<&PToken> {
        self.tokens.get(self.position)
    }

    fn advance(&mut self) -> Option<&PToken> {
        if self.is_at_end() {
            None
        } else {
            let token = &self.tokens[self.position];
            self.position += 1;
            Some(token)
        }
    }

    fn expect_token(&mut self, expected: PTokenKind) -> BuildBlockResult<&PToken> {
        match self.advance() {
            Some(token) if token.kind == expected => Ok(token),
            Some(token) => Err(PreprocessorError::UnexpectedToken {
                expected,
                found: token.kind,
            }),
            None => Err(PreprocessorError::ExpectedToken(expected)),
        }
    }

    fn consume_remaining(&mut self) -> Vec<PToken> {
        let remaining = self.tokens[self.position..].to_vec();
        self.position = self.tokens.len();
        remaining
    }
}

pub fn build_blocks(
    tokens: &[PToken],
    lines: &[PLine],
    source: &str,
) -> BuildBlockResult<Vec<Block>> {
    let mut out = Vec::with_capacity(lines.len()); // Assume one block per line, will be slightly fewer if there are for blocks.
    let mut i = 0;

    while i < lines.len() {
        let line = &lines[i];

        match line.kind {
            LineKind::Empty => {
                // Skip empty lines
                i += 1;
            }
            LineKind::DirectiveEqu => {
                let sem = sem_slice(tokens, line);
                let (name, body) = parse_equ(sem, source)?;
                out.push(Block::Equ {
                    name,
                    body,
                    span: line.span,
                });
                i += 1;
            }
            LineKind::DirectiveFor => {
                let sem = sem_slice(tokens, line);
                let (idx_name, leading_labels, count_expr) =
                    parse_for_header(sem, line.span, source)?;

                let rof_line = &lines.get(i + 1).ok_or(PreprocessorError::UnexpectedEof)?;

                if rof_line.kind != LineKind::DirectiveRof {
                    return Err(PreprocessorError::ExpectedRof);
                }

                let rof_sem = sem_slice(tokens, rof_line);

                let body_start = match line.line_break {
                    Some(br) => br.start + br.length,
                    None => line.span.start + line.span.length,
                };
                let rof_tok_span = rof_sem.first().map(|tok| tok.span).unwrap_or(rof_line.span);
                let body_end = rof_tok_span.start;

                let body_span = Span {
                    start: body_start,
                    length: body_end.saturating_sub(body_start),
                };

                let for_block = Block::For {
                    counter_name: if idx_name.is_empty() {
                        None
                    } else {
                        Some(idx_name)
                    },
                    leading_labels,
                    count_expr,
                    header_span: line.span,
                    body_span,
                };

                out.push(for_block);
                i += 2;
            }
            LineKind::DirectiveRof => {
                let _span = line.span;
                return Err(PreprocessorError::UnexpectedRof);
            }
            LineKind::CodeLike => {
                out.push(Block::Code {
                    line_idx: i as u32,
                    span: line.span,
                });
                i += 1;
            }
        }
    }

    out.shrink_to_fit();

    Ok(out)
}

fn parse_for_header(
    sem: &[PToken],
    _span: Span,
    source: &str,
) -> Result<(String, Vec<String>, Vec<PToken>), PreprocessorError> {
    // FOR header is `[label...] [counter] FOR <count_expr>`. Any
    // identifiers before the FOR keyword are accepted: pmars's `blkfor`
    // walks them as label aliases up to the (optional) final counter
    // name. We carry only the counter name out of this parser; the
    // pending labels are recorded by the caller against the FOR block's
    // first emitted instruction.

    let mut parser = Parser::new(sem);

    // Collect all leading identifiers up to the FOR keyword.
    let mut leading_idents: Vec<String> = Vec::new();
    while let Some(tok) = parser.peek() {
        if tok.kind != PTokenKind::Ident {
            break;
        }
        let advanced = parser.advance().unwrap();
        leading_idents.push(advanced.text(source).to_string());
    }

    parser.expect_token(PTokenKind::For)?;

    // The last identifier (if any) is the counter variable; everything
    // before it is a label name that pmars attaches to the FOR's first
    // emitted instruction.
    let index_name = leading_idents.pop().unwrap_or_default();

    let count_expr = parser.consume_remaining();
    if count_expr.is_empty() {
        return Err(PreprocessorError::MalformedEquDirective);
    }

    Ok((index_name, leading_idents, count_expr))
}

fn parse_equ(sem: &[PToken], source: &str) -> BuildBlockResult<(String, PToken)> {
    // TODO: Can you have multiple definitions? e.g. `a, b, c EQU 2` as with labels.

    let mut parser = Parser::new(sem);

    // Expect identifier
    let ident_token = parser.expect_token(PTokenKind::Ident)?;
    let name = ident_token.text(source).to_string();

    // Expect EQU keyword
    parser.expect_token(PTokenKind::Equ)?;

    // Expect RawString token containing the definition
    let raw_string_token = parser.expect_token(PTokenKind::RawString)?;
    let value_tokens = raw_string_token.clone();

    Ok((name, value_tokens))
}

fn sem_slice<'a>(tokens: &'a [PToken], line: &PLine) -> &'a [PToken] {
    &tokens[(line.range.start)..(line.range.start + line.sem_end as usize)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::lexer::{Lexer, PTokenKind};
    use crate::asm::preprocessor::normalize::NormalizedWarriorFile;

    fn tokenize_and_normalize(input: &str) -> (Vec<PToken>, NormalizedWarriorFile) {
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone()).unwrap();
        (tokens, normalized)
    }

    #[test]
    fn test_expect_token_basic() {
        let input = "name equ 42";
        let (tokens, _) = tokenize_and_normalize(input);
        let mut parser = Parser::new(&tokens);

        // Test successful token expectation
        let ident = parser.expect_token(PTokenKind::Ident).unwrap();
        assert_eq!(ident.text(input), "name");

        // Parser should automatically skip whitespace
        let equ = parser.expect_token(PTokenKind::Equ).unwrap();
        assert_eq!(equ.kind, PTokenKind::Equ);
    }

    #[test]
    fn test_expect_token_error() {
        let input = "name equ 42";
        let (tokens, _) = tokenize_and_normalize(input);
        let mut parser = Parser::new(&tokens);

        // Try to expect wrong token type
        let result = parser.expect_token(PTokenKind::Number);
        assert!(matches!(
            result,
            Err(PreprocessorError::UnexpectedToken {
                expected: PTokenKind::Number,
                found: PTokenKind::Ident
            })
        ));
    }

    #[test]
    fn test_expect_token_eof() {
        let input = "name";
        let (tokens, _) = tokenize_and_normalize(input);
        let mut parser = Parser::new(&tokens);

        parser.advance(); // consume "name"

        // Try to expect token when at EOF
        let result = parser.expect_token(PTokenKind::Equ);
        assert!(matches!(
            result,
            Err(PreprocessorError::ExpectedToken(PTokenKind::Equ))
        ));
    }

    #[test]
    fn test_parse_equ_basic() {
        let input = "CONSTANT equ 42";
        let (tokens, normalized) = tokenize_and_normalize(input);

        let line = &normalized.lines()[0];
        let sem = sem_slice(&tokens, line);
        let (name, body) = parse_equ(sem, input).unwrap();

        assert_eq!(name, "CONSTANT");
        assert_eq!(body.kind, PTokenKind::RawString);
        assert_eq!(body.text(input), " 42");
    }

    #[test]
    fn test_parse_equ_complex_expression() {
        let input = "SIZE equ 10 + 5 * 2";
        let (tokens, normalized) = tokenize_and_normalize(input);

        let line = &normalized.lines()[0];
        let sem = sem_slice(&tokens, line);
        let (name, body) = parse_equ(sem, input).unwrap();

        assert_eq!(name, "SIZE");
        assert_eq!(body.kind, PTokenKind::RawString);
        assert_eq!(body.text(input), " 10 + 5 * 2");
    }

    #[test]
    fn test_parse_for_header_with_index() {
        let input = "i for 10";
        let (tokens, _) = tokenize_and_normalize(input);

        // Manually create semantic tokens (just the ones we care about)
        let sem_tokens: Vec<_> = tokens.to_vec();

        let result = parse_for_header(
            &sem_tokens,
            crate::asm::types::Span::new(0, input.len()),
            input,
        )
        .unwrap();
        assert_eq!(result.0, "i");
        assert!(result.1.is_empty(), "no leading labels expected");
        assert_eq!(result.2.len(), 1);
        assert_eq!(result.2[0].kind, PTokenKind::Number);
    }

    #[test]
    fn test_parse_for_header_without_index() {
        let input = "for 5";
        let (tokens, _) = tokenize_and_normalize(input);

        let sem_tokens: Vec<_> = tokens.to_vec();

        let result = parse_for_header(
            &sem_tokens,
            crate::asm::types::Span::new(0, input.len()),
            input,
        )
        .unwrap();
        assert_eq!(result.0, ""); // Empty string for no index
        assert!(result.1.is_empty(), "no leading labels expected");
        assert_eq!(result.2.len(), 1);
        assert_eq!(result.2[0].kind, PTokenKind::Number);
    }

    #[test]
    fn test_line_break_span_detection() {
        let input = "mov 1, 2\n";
        let (_, normalized) = tokenize_and_normalize(input);

        let lines = normalized.lines();
        assert_eq!(lines.len(), 1);

        let line = &lines[0];
        assert!(line.line_break.is_some());

        let line_break = line.line_break.unwrap();
        assert_eq!(line_break.length, 1); // \n is length 1
        assert_eq!(&input[line_break.start()..line_break.end()], "\n");
    }

    #[test]
    fn test_line_break_span_crlf() {
        let input = "mov 1, 2\r\n";
        let (_, normalized) = tokenize_and_normalize(input);

        let lines = normalized.lines();
        assert_eq!(lines.len(), 1);

        let line = &lines[0];
        assert!(line.line_break.is_some());

        let line_break = line.line_break.unwrap();
        assert_eq!(line_break.length, 2); // \r\n is length 2
        assert_eq!(&input[line_break.start()..line_break.end()], "\r\n");
    }

    #[test]
    fn test_line_break_no_final_newline() {
        let input = "mov 1, 2";
        let (_, normalized) = tokenize_and_normalize(input);

        let lines = normalized.lines();
        assert_eq!(lines.len(), 1);

        let line = &lines[0];
        assert!(line.line_break.is_none()); // No line break for final line without newline
    }

    #[test]
    fn test_build_blocks_integration() {
        let input = "CONST equ 42\nfor i\n  mov 1, 2\nrof\n";
        let (tokens, normalized) = tokenize_and_normalize(input);

        let blocks = build_blocks(&tokens, normalized.lines(), input).unwrap();

        // Should have EQU block and FOR block
        assert_eq!(blocks.len(), 2);

        match &blocks[0] {
            Block::Equ { name, .. } => assert_eq!(name, "CONST"),
            _ => panic!("Expected first block to be EQU"),
        }

        match &blocks[1] {
            Block::For { .. } => {} // Success
            _ => panic!("Expected second block to be FOR"),
        }
    }

    fn load_warrior(name: &str) -> String {
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");
        let warrior_path = warriors_dir.join(format!("{}.red", name));
        std::fs::read_to_string(warrior_path).unwrap()
    }

    fn build_blocks_from_source(source: &str) -> Vec<Block> {
        let (tokens, normalized) = tokenize_and_normalize(source);
        build_blocks(&tokens, normalized.lines(), source).unwrap()
    }

    // Snapshot tests for warrior files
    macro_rules! snapshot_warrior_blocks {
        ($name:ident) => {
            mod $name {
                use super::*;

                #[test]
                fn build_blocks_snapshot() {
                    let content = load_warrior(stringify!($name));
                    let blocks = build_blocks_from_source(&content);
                    let block_displays: Vec<String> = blocks
                        .iter()
                        .map(|block| block.show_string(&content))
                        .collect();
                    insta::assert_debug_snapshot!(block_displays);
                }
            }
        };
    }

    snapshot_warrior_blocks!(aeka);
    snapshot_warrior_blocks!(flashpaper);
    snapshot_warrior_blocks!(pspace);
    snapshot_warrior_blocks!(rave);
    snapshot_warrior_blocks!(test_eval);
    snapshot_warrior_blocks!(validate);

    // ==========================================================================
    // FOR/ROF Edge Case Tests - Documenting block building behavior
    // ==========================================================================

    #[test]
    fn test_for_block_pspace_style_comment() {
        // Reproduce the FOR 0 comment pattern from pspace.red
        // This works because keywords "for" and "rof" appear MID-LINE, not at line start
        let input =
            "for 0\n    This is a block comment.\n    It can mention for and rof freely.\nrof\n";

        let (tokens, normalized) = tokenize_and_normalize(input);
        let blocks = build_blocks(&tokens, normalized.lines(), input).unwrap();

        // Should have one FOR block
        let for_blocks: Vec<_> = blocks
            .iter()
            .filter(|b| matches!(b, Block::For { .. }))
            .collect();
        assert_eq!(for_blocks.len(), 1);

        if let Block::For {
            count_expr,
            body_span,
            ..
        } = &for_blocks[0]
        {
            // count_expr should contain the "0" token
            assert!(count_expr.iter().any(|t| t.kind == PTokenKind::Number));

            // body_span should cover the comment content
            let body_content = &input[body_span.start()..body_span.end()];
            assert!(
                body_content.contains("mention for and rof"),
                "Body should contain the comment text with mid-line keywords"
            );
        } else {
            panic!("Expected FOR block");
        }
    }

    #[test]
    fn test_for_block_with_nested_for_rof() {
        // Test that nested FOR/ROF is properly contained in the body
        let input = "for OUTER\n  for INNER\n    code\n  rof\nrof\n";

        let (tokens, normalized) = tokenize_and_normalize(input);
        let blocks = build_blocks(&tokens, normalized.lines(), input).unwrap();

        // Should have one FOR block (the outer one)
        let for_blocks: Vec<_> = blocks
            .iter()
            .filter(|b| matches!(b, Block::For { .. }))
            .collect();
        assert_eq!(for_blocks.len(), 1, "Should have exactly one FOR block");

        if let Block::For { body_span, .. } = &for_blocks[0] {
            let body_content = &input[body_span.start()..body_span.end()];
            // Body should contain the nested FOR/ROF structure
            assert!(
                body_content.contains("for INNER"),
                "Body should contain nested FOR"
            );
            assert!(
                body_content.contains("rof"),
                "Body should contain inner ROF"
            );
        }
    }
}
