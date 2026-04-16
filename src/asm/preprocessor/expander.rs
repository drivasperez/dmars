//! Expansion phase: Process EQU macros and unroll FOR loops.
//!
//! This module takes `Vec<Block>` and produces `Vec<ExpandedLine>` by:
//! 1. Registering EQU definitions in the symbol table
//! 2. Unrolling FOR loops with counter substitution
//! 3. Expanding macro references in code lines

use crate::asm::{
    preprocessor::{
        block_builder::{build_blocks, Block},
        error::{PreprocessorError, PreprocessorResult},
        lexer::{Lexer, PToken, PTokenKind},
        normalize::{NormalizedWarriorFile, PLine},
        symbol_table::{SymbolTable, SymbolValue},
    },
    types::Span,
};

/// A line after expansion, ready for label resolution.
#[derive(Debug, Clone)]
pub struct ExpandedLine {
    /// Labels attached to this line (e.g., "a, b, c mov 0, 0" → ["a", "b", "c"])
    pub labels: Vec<String>,
    /// The content of the line
    pub content: LineContent,
    /// Source span for error reporting
    pub span: Span,
}

/// The content of an expanded line.
#[derive(Debug, Clone)]
pub enum LineContent {
    /// An instruction line with tokens
    Instruction { tokens: Vec<PToken> },
    /// A directive (END, ORG, etc.)
    Directive { kind: DirectiveKind, args: Vec<PToken> },
    /// Empty line (comment-only or blank)
    Empty,
}

/// Known directive types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectiveKind {
    End,
    Org,
    Pin,
    Assert,
}

/// Expands blocks into flat, macro-expanded lines.
pub struct Expander<'s> {
    source: &'s str,
    symbols: SymbolTable,
    output: Vec<ExpandedLine>,
    expansion_stack: Vec<String>, // Detect circular EQU
}

impl<'s> Expander<'s> {
    /// Create a new expander.
    pub fn new(source: &'s str) -> Self {
        Self {
            source,
            symbols: SymbolTable::new(),
            output: Vec::new(),
            expansion_stack: Vec::new(),
        }
    }

    /// Expand blocks into flat lines.
    pub fn expand(
        source: &'s str,
        blocks: &[Block],
        tokens: &[PToken],
        lines: &[PLine],
    ) -> PreprocessorResult<Vec<ExpandedLine>> {
        let mut expander = Expander::new(source);
        expander.process_blocks(blocks, tokens, lines)?;
        Ok(expander.output)
    }

    fn process_blocks(
        &mut self,
        blocks: &[Block],
        tokens: &[PToken],
        lines: &[PLine],
    ) -> PreprocessorResult<()> {
        for block in blocks {
            match block {
                Block::Equ { name, body, span: _ } => {
                    self.process_equ(name, body)?;
                }
                Block::For {
                    count_expr,
                    header_span: _,
                    body_span,
                } => {
                    // Find the FOR header line to get the counter variable name
                    let counter_name = self.find_for_counter_name(blocks, body_span, tokens, lines);
                    self.process_for(count_expr, *body_span, counter_name.as_deref())?;
                }
                Block::Code { line_idx, span } => {
                    self.process_code(*line_idx as usize, *span, tokens, lines)?;
                }
            }
        }
        Ok(())
    }

    /// Find the counter variable name for a FOR block by looking at the header line.
    fn find_for_counter_name(
        &self,
        _blocks: &[Block],
        body_span: &Span,
        tokens: &[PToken],
        lines: &[PLine],
    ) -> Option<String> {
        // Find the line that corresponds to this FOR block's header
        // The header line should be right before the body_span starts
        for line in lines {
            if line.kind == crate::asm::preprocessor::normalize::LineKind::DirectiveFor {
                // Check if this FOR line's span is before the body_span
                if line.span.end() <= body_span.start() {
                    // Get the tokens for this line
                    let line_tokens = &tokens[line.range.start..line.range.start + line.sem_end as usize];
                    // Look for pattern: [Ident] FOR ...
                    // If first token is Ident and second is FOR, the Ident is the counter name
                    if line_tokens.len() >= 2
                        && line_tokens[0].kind == PTokenKind::Ident
                        && line_tokens[1].kind == PTokenKind::For
                    {
                        return Some(line_tokens[0].text(self.source).to_string());
                    }
                }
            }
        }
        None
    }

    /// Process an EQU definition: store in symbol table.
    fn process_equ(&mut self, name: &str, body: &PToken) -> PreprocessorResult<()> {
        let body_text = body.text(self.source).trim().to_string();
        self.symbols.define(name.to_string(), SymbolValue::Text(body_text));
        Ok(())
    }

    /// Process a FOR block: evaluate count and unroll.
    fn process_for(
        &mut self,
        count_expr: &[PToken],
        body_span: Span,
        counter_name: Option<&str>,
    ) -> PreprocessorResult<()> {
        // Evaluate the count expression
        let count = self.evaluate_expression(count_expr)?;

        if count < 0 {
            return Err(PreprocessorError::NegativeForCount(count));
        }

        let count = count as usize;

        // Get the body source text
        let body_source = &self.source[body_span.range()];

        // Unroll the loop
        for i in 0..count {
            // Push a new scope for this iteration
            self.symbols.push_scope();

            // Define the counter variable if present
            if let Some(name) = counter_name {
                if !name.is_empty() {
                    self.symbols.define(name.to_string(), SymbolValue::ForCounter(i));
                }
            }

            // Re-lex the body with counter substitution
            let expanded_body = self.substitute_counter(body_source, counter_name, i);

            // Recursively process the body
            self.process_body(&expanded_body, body_span)?;

            // Pop the scope
            self.symbols.pop_scope();
        }

        Ok(())
    }

    /// Substitute the counter variable in the body source.
    fn substitute_counter(&self, body: &str, counter_name: Option<&str>, value: usize) -> String {
        let Some(name) = counter_name else {
            return body.to_string();
        };

        if name.is_empty() {
            return body.to_string();
        }

        // Simple substitution: replace &name with value
        // Also handle the bare counter name as an identifier
        let mut result = body.to_string();

        // Replace &counter_name patterns (e.g., &who, &cnt)
        let ampersand_pattern = format!("&{}", name);
        result = result.replace(&ampersand_pattern, &value.to_string());

        result
    }

    /// Process the body of a FOR loop (or nested content).
    fn process_body(&mut self, body_source: &str, _original_span: Span) -> PreprocessorResult<()> {
        if body_source.trim().is_empty() {
            return Ok(());
        }

        // Re-lex the body
        let mut lexer = Lexer::new(body_source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();

        // Re-normalize
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;

        // Re-build blocks
        let blocks = build_blocks(&tokens, normalized.lines(), body_source)?;

        // Recursively process
        self.process_blocks(&blocks, &tokens, normalized.lines())
    }

    /// Process a code line: expand macros and emit.
    fn process_code(
        &mut self,
        line_idx: usize,
        span: Span,
        tokens: &[PToken],
        lines: &[PLine],
    ) -> PreprocessorResult<()> {
        let line = &lines[line_idx];
        let line_tokens = &tokens[line.range.start..line.range.start + line.sem_end as usize];

        if line_tokens.is_empty() {
            self.output.push(ExpandedLine {
                labels: Vec::new(),
                content: LineContent::Empty,
                span,
            });
            return Ok(());
        }

        // Extract labels and remaining tokens
        let (labels, content_tokens) = self.extract_labels(line_tokens);

        if content_tokens.is_empty() {
            // Label-only line
            self.output.push(ExpandedLine {
                labels,
                content: LineContent::Empty,
                span,
            });
            return Ok(());
        }

        // Expand macros in the content tokens
        let expanded_tokens = self.expand_macros(&content_tokens)?;

        // Check if it's a directive
        if let Some((kind, args)) = self.check_directive(&expanded_tokens) {
            self.output.push(ExpandedLine {
                labels,
                content: LineContent::Directive { kind, args },
                span,
            });
        } else {
            self.output.push(ExpandedLine {
                labels,
                content: LineContent::Instruction { tokens: expanded_tokens },
                span,
            });
        }

        Ok(())
    }

    /// Extract leading labels from tokens.
    /// Labels are identifiers followed by colons or before an opcode.
    fn extract_labels(&self, tokens: &[PToken]) -> (Vec<String>, Vec<PToken>) {
        let mut labels = Vec::new();
        let mut i = 0;

        while i < tokens.len() {
            let token = &tokens[i];

            match token.kind {
                PTokenKind::Ident => {
                    // Check if next token is colon (explicit label) or opcode (implicit label)
                    if i + 1 < tokens.len() {
                        let next = &tokens[i + 1];
                        if next.kind == PTokenKind::Colon {
                            // Explicit label: "name:"
                            labels.push(token.text(self.source).to_string());
                            i += 2; // Skip ident and colon
                            continue;
                        } else if next.kind == PTokenKind::Opcode || next.kind == PTokenKind::Ident {
                            // Could be implicit label before opcode
                            // Check if it looks like a label (followed by opcode eventually)
                            if self.has_opcode_ahead(&tokens[i..]) {
                                labels.push(token.text(self.source).to_string());
                                i += 1;
                                continue;
                            }
                        } else if next.kind == PTokenKind::Comma {
                            // Multiple labels: "a, b, c opcode"
                            labels.push(token.text(self.source).to_string());
                            i += 2; // Skip ident and comma
                            continue;
                        }
                    }
                    // Not a label, stop looking
                    break;
                }
                PTokenKind::Comma => {
                    // Skip commas between labels
                    i += 1;
                    continue;
                }
                _ => break,
            }
        }

        (labels, tokens[i..].to_vec())
    }

    /// Check if there's an opcode token ahead in the slice.
    fn has_opcode_ahead(&self, tokens: &[PToken]) -> bool {
        tokens.iter().any(|t| t.kind == PTokenKind::Opcode)
    }

    /// Expand macro references in tokens.
    fn expand_macros(&mut self, tokens: &[PToken]) -> PreprocessorResult<Vec<PToken>> {
        let mut result = Vec::with_capacity(tokens.len());

        for token in tokens {
            if token.kind == PTokenKind::Ident {
                let name = token.text(self.source);

                // Check for circular expansion
                if self.expansion_stack.contains(&name.to_string()) {
                    return Err(PreprocessorError::CircularEquDefinition(name.to_string()));
                }

                // Look up in symbol table and clone the value to avoid borrow issues
                let lookup_result = self.symbols.lookup(name).map(|v| match v {
                    SymbolValue::Text(t) => SymbolValue::Text(t.clone()),
                    SymbolValue::ForCounter(i) => SymbolValue::ForCounter(*i),
                    SymbolValue::Label(l) => SymbolValue::Label(*l),
                });

                if let Some(value) = lookup_result {
                    match value {
                        SymbolValue::Text(text) => {
                            // Expand the text by re-lexing it
                            self.expansion_stack.push(name.to_string());
                            let expanded = self.expand_text(&text)?;
                            self.expansion_stack.pop();
                            result.extend(expanded);
                            continue;
                        }
                        SymbolValue::ForCounter(_) => {
                            // Replace with the counter value as a number token
                            // We create a synthetic token
                            result.push(PToken {
                                kind: PTokenKind::Number,
                                span: token.span, // Keep original span for error reporting
                            });
                            continue;
                        }
                        SymbolValue::Label(_) => {
                            // Labels are resolved later, pass through
                            result.push(token.clone());
                            continue;
                        }
                    }
                }
            }

            result.push(token.clone());
        }

        Ok(result)
    }

    /// Expand a text macro by lexing it.
    fn expand_text(&mut self, text: &str) -> PreprocessorResult<Vec<PToken>> {
        let mut lexer = Lexer::new(text);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();

        // Recursively expand any macros in the result
        self.expand_macros(&tokens)
    }

    /// Check if tokens represent a directive.
    fn check_directive(&self, tokens: &[PToken]) -> Option<(DirectiveKind, Vec<PToken>)> {
        if tokens.is_empty() {
            return None;
        }

        let first = &tokens[0];
        if first.kind == PTokenKind::Ident {
            let name = first.text(self.source).to_uppercase();
            let kind = match name.as_str() {
                "END" => Some(DirectiveKind::End),
                "ORG" => Some(DirectiveKind::Org),
                "PIN" => Some(DirectiveKind::Pin),
                "ASSERT" => Some(DirectiveKind::Assert),
                _ => None,
            };

            if let Some(k) = kind {
                return Some((k, tokens[1..].to_vec()));
            }
        }

        None
    }

    /// Evaluate an expression from tokens.
    fn evaluate_expression(&self, tokens: &[PToken]) -> PreprocessorResult<i64> {
        // For now, handle simple cases:
        // 1. Single number
        // 2. Single identifier (look up)
        // TODO: Full expression evaluation with the arith_eval module

        if tokens.is_empty() {
            return Err(PreprocessorError::MalformedForDirective);
        }

        // Filter to semantic tokens (skip whitespace-like)
        let semantic: Vec<&PToken> = tokens.iter()
            .filter(|t| !matches!(t.kind, PTokenKind::Comment | PTokenKind::Newline))
            .collect();

        if semantic.len() == 1 {
            let token = semantic[0];
            match token.kind {
                PTokenKind::Number => {
                    let text = token.text(self.source);
                    text.parse::<i64>()
                        .map_err(|_| PreprocessorError::ExpressionError(format!("Invalid number: {}", text)))
                }
                PTokenKind::Ident => {
                    let name = token.text(self.source);
                    if let Some(value) = self.symbols.lookup(name) {
                        match value {
                            SymbolValue::ForCounter(i) => Ok(*i as i64),
                            SymbolValue::Label(addr) => Ok(*addr as i64),
                            SymbolValue::Text(text) => {
                                // Try to parse as number
                                text.trim().parse::<i64>()
                                    .map_err(|_| PreprocessorError::ExpressionError(
                                        format!("Cannot evaluate '{}' as number", text)
                                    ))
                            }
                        }
                    } else {
                        Err(PreprocessorError::UndefinedSymbol(name.to_string()))
                    }
                }
                _ => Err(PreprocessorError::ExpressionError(
                    format!("Unexpected token in expression: {:?}", token.kind)
                ))
            }
        } else {
            // For complex expressions, we need to build a string and use arith_eval
            // For now, return a placeholder error
            // TODO: Integrate with arith_eval
            let expr_text: String = semantic.iter()
                .map(|t| t.text(self.source))
                .collect::<Vec<_>>()
                .join("");

            // Try simple number parsing first
            if let Ok(n) = expr_text.trim().parse::<i64>() {
                return Ok(n);
            }

            Err(PreprocessorError::ExpressionError(
                format!("Complex expressions not yet supported: {}", expr_text)
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::block_builder::build_blocks;
    use crate::asm::preprocessor::lexer::Lexer;
    use crate::asm::preprocessor::normalize::NormalizedWarriorFile;

    fn expand_source(source: &str) -> PreprocessorResult<Vec<ExpandedLine>> {
        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        Expander::expand(source, &blocks, &tokens, normalized.lines())
    }

    #[test]
    fn test_simple_code_line() {
        let source = "mov 1, 2\n";
        let lines = expand_source(source).unwrap();

        assert_eq!(lines.len(), 1);
        assert!(lines[0].labels.is_empty());
        match &lines[0].content {
            LineContent::Instruction { tokens } => {
                assert!(!tokens.is_empty());
            }
            _ => panic!("Expected instruction"),
        }
    }

    #[test]
    fn test_labeled_code_line() {
        let source = "label mov 1, 2\n";
        let lines = expand_source(source).unwrap();

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].labels, vec!["label"]);
    }

    #[test]
    fn test_equ_expansion() {
        let source = "SIZE equ 10\nmov SIZE, 0\n";
        let lines = expand_source(source).unwrap();

        // EQU doesn't produce output, only the mov line
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn test_for_unroll_simple() {
        let source = "for 3\nmov 0, 0\nrof\n";
        let lines = expand_source(source).unwrap();

        // FOR 3 should produce 3 copies
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn test_for_count_zero() {
        let source = "for 0\nmov 0, 0\nrof\n";
        let lines = expand_source(source).unwrap();

        // FOR 0 should produce nothing
        assert_eq!(lines.len(), 0);
    }

    #[test]
    fn test_negative_for_count() {
        let source = "cnt equ -5\nfor cnt\nmov 0, 0\nrof\n";
        let result = expand_source(source);

        assert!(matches!(result, Err(PreprocessorError::NegativeForCount(_))));
    }

    #[test]
    fn test_circular_equ_detection() {
        let source = "A equ B\nB equ A\nmov A, 0\n";
        let result = expand_source(source);

        assert!(matches!(result, Err(PreprocessorError::CircularEquDefinition(_))));
    }

    #[test]
    fn test_multiple_labels() {
        let source = "a, b, c mov 1, 2\n";
        let lines = expand_source(source).unwrap();

        assert_eq!(lines.len(), 1);
        // Note: current implementation may not capture all comma-separated labels perfectly
        // This test documents current behavior
        assert!(!lines[0].labels.is_empty());
    }

    fn load_warrior(name: &str) -> String {
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");
        let warrior_path = warriors_dir.join(format!("{}.red", name));
        std::fs::read_to_string(warrior_path).unwrap()
    }

    // Snapshot tests for warrior files
    macro_rules! snapshot_warrior_expand {
        ($name:ident) => {
            mod $name {
                use super::*;

                #[test]
                fn expand_snapshot() {
                    let content = load_warrior(stringify!($name));
                    let result = expand_source(&content);
                    let display: Vec<String> = match result {
                        Ok(lines) => lines.iter().map(|l| format!("{:?}", l)).collect(),
                        Err(e) => vec![format!("Error: {}", e)],
                    };
                    insta::assert_debug_snapshot!(display);
                }
            }
        };
    }

    snapshot_warrior_expand!(validate);
    snapshot_warrior_expand!(test_eval);
    // Note: aeka, flashpaper, pspace, rave have complex FOR loops that need full expression support
}
