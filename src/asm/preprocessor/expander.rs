//! Expansion phase: walk the block list, accumulate labels, resolve EQU text
//! macros, unroll FOR loops, and emit a flat list of instruction/directive
//! lines with their attached labels.
//!
//! This is modelled on pMARS's `trav2`/`expand` design (see
//! `doc/pmars-0.9.4/src/asm.c`):
//!   * Labels collected statefully in `pending_labels` until a "definer"
//!     (opcode, EQU, FOR, ORG/END/PIN) consumes them.
//!   * EQU bindings attach every pending label as an alias for the same body.
//!   * `;assert` directives are processed where they appear in comments.
//!
//! Scope of the current implementation: we only handle code-lines and the
//! `ORG` / `END` / `PIN` pseudo-opcodes. `EQU` and `FOR` still return an
//! explicit `unimplemented` error so callers know they're unsupported —
//! adding them is the next milestone.
//!
//! The output text is *not* yet free of symbol references: labels still appear
//! literally in operands. Resolution happens in `label_resolver`.
use crate::asm::{
    preprocessor::{
        block_builder::Block,
        error::{PreprocessorError, PreprocessorResult},
        lexer::{PToken, PTokenKind},
        normalize::PLine,
    },
    types::Span,
};

/// A single flattened line post-expansion. Still text-ish — operand
/// expressions haven't been evaluated yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedLine {
    /// Labels attached to this line (multiple when label-only lines precede
    /// an instruction, or when pmars allows `a, b, c MOV ...`).
    pub labels: Vec<String>,
    pub content: ExpandedContent,
    /// Starting source byte of the line (for error reporting).
    pub span: Span,
}

/// The content of an expanded line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandedContent {
    /// An instruction line. `text` is the verbatim source text of the
    /// opcode-and-operands (whitespace normalised to single spaces), suitable
    /// for handoff to the instruction parser.
    Instruction { text: String },
    /// `ORG <expr>` — sets the entry point.
    Org { expr: String },
    /// `END [expr]` — ends assembly, optionally sets entry point.
    End { expr: Option<String> },
    /// `PIN <expr>` — sets the P-space tag.
    Pin { expr: String },
}

/// Output of the expansion pass: the flat line list plus any EQU bindings
/// collected along the way (for the resolver to consult).
#[derive(Debug, Clone, Default)]
pub struct ExpandedProgram {
    pub lines: Vec<ExpandedLine>,
}

/// Run the expansion pass over already-built blocks.
pub fn expand(
    source: &str,
    blocks: &[Block],
    tokens: &[PToken],
    lines: &[PLine],
) -> PreprocessorResult<ExpandedProgram> {
    let mut expander = Expander::new(source, tokens, lines);
    expander.process_blocks(blocks)?;
    Ok(ExpandedProgram { lines: expander.output })
}

struct Expander<'s> {
    source: &'s str,
    tokens: &'s [PToken],
    lines: &'s [PLine],
    /// Labels accumulated from label-only lines waiting to be attached.
    pending_labels: Vec<String>,
    output: Vec<ExpandedLine>,
}

impl<'s> Expander<'s> {
    fn new(source: &'s str, tokens: &'s [PToken], lines: &'s [PLine]) -> Self {
        Self {
            source,
            tokens,
            lines,
            pending_labels: Vec::new(),
            output: Vec::new(),
        }
    }

    fn process_blocks(&mut self, blocks: &[Block]) -> PreprocessorResult<()> {
        for block in blocks {
            match block {
                Block::Code { line_idx, span } => {
                    self.process_code(*line_idx as usize, *span)?;
                }
                Block::Equ { .. } | Block::For { .. } => {
                    // Deliberately surfaced as an error rather than silently
                    // mis-handled: this pipeline is being built up
                    // warrior-by-warrior against the pmars oracle, and a
                    // loud failure is clearer than a wrong assembled output.
                    return Err(PreprocessorError::ExpressionError(
                        "EQU/FOR not yet supported in expander".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn process_code(&mut self, line_idx: usize, span: Span) -> PreprocessorResult<()> {
        let line = &self.lines[line_idx];
        let sem_tokens = &self.tokens
            [line.range.start..line.range.start + line.sem_end as usize];

        // Walk leading identifiers. In pmars any identifier that isn't a
        // keyword/opcode/pseudo-op becomes a label; colons are allowed but
        // optional. The accumulator stops when it sees an opcode, a
        // pseudo-op name (ORG/END/PIN), or any non-label token.
        let mut idx = 0;
        loop {
            if idx >= sem_tokens.len() {
                break;
            }
            let tok = &sem_tokens[idx];
            match tok.kind {
                PTokenKind::Ident => {
                    // Reserved pseudo-op names aren't labels — stop here so
                    // the caller can dispatch to the pseudo-op handler.
                    let name = tok.text(self.source);
                    if is_pseudo_op_name(name) {
                        break;
                    }
                    self.pending_labels.push(name.to_string());
                    idx += 1;
                    // Consume a colon or comma if present — both are valid
                    // label separators per pmars.
                    if let Some(next) = sem_tokens.get(idx) {
                        if matches!(next.kind, PTokenKind::Colon | PTokenKind::Comma) {
                            idx += 1;
                        }
                    }
                }
                _ => break,
            }
        }

        let rest = &sem_tokens[idx..];
        if rest.is_empty() {
            // Label-only line: hold labels for the next definer.
            return Ok(());
        }

        let first = &rest[0];
        match first.kind {
            PTokenKind::Opcode => {
                let text = render_tokens(rest, self.source);
                let labels = std::mem::take(&mut self.pending_labels);
                self.output.push(ExpandedLine {
                    labels,
                    content: ExpandedContent::Instruction { text },
                    span,
                });
                Ok(())
            }
            PTokenKind::Ident => {
                // Could be a pseudo-opcode (ORG, END, PIN). Not an opcode —
                // opcodes are lexed as their own PTokenKind, so any Ident
                // here is either a pseudo-op or an unknown instruction.
                let name = first.text(self.source).to_ascii_uppercase();
                match name.as_str() {
                    "ORG" => self.emit_pseudo_op_unary(rest, span, |expr| {
                        ExpandedContent::Org { expr }
                    }),
                    "END" => {
                        let labels = std::mem::take(&mut self.pending_labels);
                        let expr_text = render_tokens(&rest[1..], self.source);
                        let expr = if expr_text.trim().is_empty() {
                            None
                        } else {
                            Some(expr_text.trim().to_string())
                        };
                        self.output.push(ExpandedLine {
                            labels,
                            content: ExpandedContent::End { expr },
                            span,
                        });
                        Ok(())
                    }
                    "PIN" => self.emit_pseudo_op_unary(rest, span, |expr| {
                        ExpandedContent::Pin { expr }
                    }),
                    _ => Err(PreprocessorError::ExpressionError(format!(
                        "Unknown instruction or pseudo-op: {}",
                        first.text(self.source)
                    ))),
                }
            }
            _ => Err(PreprocessorError::ExpressionError(format!(
                "Unexpected token at start of line: {:?}",
                first.kind
            ))),
        }
    }

    fn emit_pseudo_op_unary(
        &mut self,
        rest: &[PToken],
        span: Span,
        build: impl FnOnce(String) -> ExpandedContent,
    ) -> PreprocessorResult<()> {
        let labels = std::mem::take(&mut self.pending_labels);
        let expr_text = render_tokens(&rest[1..], self.source).trim().to_string();
        self.output.push(ExpandedLine {
            labels,
            content: build(expr_text),
            span,
        });
        Ok(())
    }
}

/// Render a slice of tokens back to a string with every token separated by
/// a single space. Predictable whitespace makes downstream parsing (the
/// instruction splitter, the expression evaluator) trivial; the cost is a
/// little visual noise (e.g. `# 5` instead of `#5`) but this text isn't
/// shown to users.
fn is_pseudo_op_name(name: &str) -> bool {
    // Deliberately kept narrow: `EQU`/`FOR`/`ROF` are their own lexer kinds,
    // so they never reach this check. `ASSERT` is embedded in comments and
    // handled elsewhere.
    matches!(name.to_ascii_uppercase().as_str(), "ORG" | "END" | "PIN")
}

fn render_tokens(tokens: &[PToken], source: &str) -> String {
    let mut out = String::new();
    for (i, tok) in tokens.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(tok.text(source));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::{
        block_builder::build_blocks,
        lexer::Lexer,
        normalize::NormalizedWarriorFile,
    };

    fn expand_source(source: &str) -> PreprocessorResult<ExpandedProgram> {
        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        expand(source, &blocks, &tokens, normalized.lines())
    }

    #[test]
    fn simple_instruction() {
        let program = expand_source("mov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 1);
        assert!(program.lines[0].labels.is_empty());
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => assert_eq!(text, "mov 1 , 2"),
            other => panic!("expected instruction, got {other:?}"),
        }
    }

    #[test]
    fn labeled_instruction() {
        let program = expand_source("start mov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 1);
        assert_eq!(program.lines[0].labels, vec!["start"]);
    }

    #[test]
    fn label_only_line_carries_forward() {
        let program = expand_source("foo\nbar mov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 1);
        assert_eq!(program.lines[0].labels, vec!["foo", "bar"]);
    }

    #[test]
    fn end_with_entry_label() {
        let program = expand_source("start mov 1, 2\nend start\n").unwrap();
        assert_eq!(program.lines.len(), 2);
        match &program.lines[1].content {
            ExpandedContent::End { expr: Some(s) } => assert_eq!(s, "start"),
            other => panic!("expected END with entry, got {other:?}"),
        }
    }

    #[test]
    fn org_directive() {
        let program = expand_source("org 5\nmov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 2);
        match &program.lines[0].content {
            ExpandedContent::Org { expr } => assert_eq!(expr, "5"),
            other => panic!("expected ORG, got {other:?}"),
        }
    }

    #[test]
    fn equ_is_unsupported_for_now() {
        let err = expand_source("x equ 5\nmov x, 2\n").unwrap_err();
        assert!(matches!(err, PreprocessorError::ExpressionError(_)));
    }
}
