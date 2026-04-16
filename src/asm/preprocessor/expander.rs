//! Expansion phase: walk the block list, accumulate labels, resolve EQU text
//! macros, unroll FOR loops, and emit a flat list of instruction/directive
//! lines with their attached labels.
//!
//! This is modelled on pMARS's `trav2`/`expand` design (see
//! `doc/pmars-0.9.4/src/asm.c`):
//!   * Labels collected statefully in `pending_labels` until a "definer"
//!     (opcode, EQU, FOR, ORG/END/PIN) consumes them.
//!   * EQU bindings attach every pending label as an alias for the same body.
//!   * EQU references substitute *text*, recursively, at use-time (matching
//!     pMARS's `equsub`). Bodies are stored verbatim so forward references
//!     resolve correctly at reference time, not definition time.
//!   * `;assert` directives are processed where they appear in comments.
//!
//! Scope of the current implementation: code-lines, EQU, ORG/END/PIN.
//! FOR still returns an explicit not-yet-supported error.
//!
//! The output text is *not* yet free of symbol references: labels still appear
//! literally in operands. Label-to-address resolution happens in `encoder`.
use std::collections::HashMap;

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
    expand_with_macros(source, blocks, tokens, lines, HashMap::new())
}

/// Like [`expand`], but seeds the text-macro table with `initial_macros`
/// first — caller supplies e.g. `Config::predefined_macros()` here so
/// `CORESIZE`, `ROUNDS`, etc. substitute textually in pass 1 (matching
/// pmars's `addpredefs`).
pub fn expand_with_macros(
    source: &str,
    blocks: &[Block],
    tokens: &[PToken],
    lines: &[PLine],
    initial_macros: HashMap<String, String>,
) -> PreprocessorResult<ExpandedProgram> {
    let mut expander = Expander::new(source, tokens, lines);
    expander.text_macros = initial_macros;
    expander.process_blocks(blocks)?;
    Ok(ExpandedProgram { lines: expander.output })
}

struct Expander<'s> {
    source: &'s str,
    tokens: &'s [PToken],
    lines: &'s [PLine],
    /// Labels accumulated from label-only lines waiting to be attached.
    pending_labels: Vec<String>,
    /// EQU name → body text. Multiple names can point at the same body when
    /// a label-only line precedes the EQU.
    text_macros: HashMap<String, String>,
    output: Vec<ExpandedLine>,
}

impl<'s> Expander<'s> {
    fn new(source: &'s str, tokens: &'s [PToken], lines: &'s [PLine]) -> Self {
        Self {
            source,
            tokens,
            lines,
            pending_labels: Vec::new(),
            text_macros: HashMap::new(),
            output: Vec::new(),
        }
    }

    fn process_blocks(&mut self, blocks: &[Block]) -> PreprocessorResult<()> {
        for block in blocks {
            match block {
                Block::Code { line_idx, span } => {
                    self.process_code(*line_idx as usize, *span)?;
                }
                Block::Equ { name, body, .. } => {
                    self.process_equ(name, body)?;
                }
                Block::For { .. } => {
                    return Err(PreprocessorError::ExpressionError(
                        "FOR not yet supported in expander".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Register an EQU binding. Every currently-pending label becomes an
    /// alias for this body alongside the explicit name, matching pMARS's
    /// `equtbl` (one `ref_st` with a `grp_st` chain of names).
    fn process_equ(&mut self, name: &str, body: &PToken) -> PreprocessorResult<()> {
        let body_text = body.text(self.source).trim().to_string();
        let mut names: Vec<String> = std::mem::take(&mut self.pending_labels);
        names.push(name.to_string());
        for alias in names {
            if self.text_macros.insert(alias.clone(), body_text.clone()).is_some() {
                return Err(PreprocessorError::LabelRedefinition(alias));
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
                let raw = render_tokens(rest, self.source);
                let text = self.expand_macros(&raw)?;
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
                        let raw = render_tokens(&rest[1..], self.source);
                        let expanded = self.expand_macros(&raw)?;
                        let expr = if expanded.trim().is_empty() {
                            None
                        } else {
                            Some(expanded.trim().to_string())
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
        let raw = render_tokens(&rest[1..], self.source);
        let expr_text = self.expand_macros(&raw)?.trim().to_string();
        self.output.push(ExpandedLine {
            labels,
            content: build(expr_text),
            span,
        });
        Ok(())
    }

    /// Recursively replace every identifier that names an EQU binding with
    /// its body text, detecting cycles. Non-EQU identifiers (labels, FOR
    /// counters, register variables) pass through untouched — they're
    /// resolved later by the evaluator.
    fn expand_macros(&self, text: &str) -> PreprocessorResult<String> {
        let mut visit: Vec<String> = Vec::new();
        expand_text(text, &self.text_macros, &mut visit)
    }
}

fn expand_text(
    text: &str,
    macros: &HashMap<String, String>,
    visit: &mut Vec<String>,
) -> PreprocessorResult<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let name = &text[start..i];
            if let Some(body) = macros.get(name) {
                if visit.iter().any(|v| v == name) {
                    return Err(PreprocessorError::CircularEquDefinition(name.to_string()));
                }
                visit.push(name.to_string());
                let expanded = expand_text(body, macros, visit)?;
                visit.pop();
                // Parenthesise to keep the substituted body from tangling
                // with surrounding operators (e.g. `-FOO` where FOO=`a+b`).
                out.push('(');
                out.push_str(&expanded);
                out.push(')');
            } else {
                out.push_str(name);
            }
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    Ok(out)
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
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
    fn equ_substitutes_in_instruction_text() {
        let program = expand_source("N equ 5\nmov N, N\n").unwrap();
        assert_eq!(program.lines.len(), 1);
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => {
                // Body "5" gets wrapped in parens on substitution.
                assert_eq!(text, "mov (5) , (5)");
            }
            other => panic!("expected instruction, got {other:?}"),
        }
    }

    #[test]
    fn equ_recursive_substitution() {
        let program = expand_source("A equ 1\nB equ A+A\nmov B, 0\n").unwrap();
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => {
                assert_eq!(text, "mov ((1)+(1)) , 0");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn equ_forward_reference_resolves_at_use_time() {
        // pmars stores EQU bodies verbatim; the forward-ref to A only has
        // to be defined by the time B is *referenced*, not *defined*.
        let program = expand_source("B equ A+1\nA equ 5\nmov B, 0\n").unwrap();
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => {
                assert_eq!(text, "mov ((5)+1) , 0");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn equ_circular_is_detected() {
        let err = expand_source("A equ B\nB equ A\nmov A, 0\n").unwrap_err();
        assert!(matches!(err, PreprocessorError::CircularEquDefinition(_)));
    }

    #[test]
    fn pending_labels_alias_equ() {
        // `foo\nbar equ 5` — both `foo` and `bar` name the same text macro.
        let program = expand_source("foo\nbar equ 5\nmov foo, bar\n").unwrap();
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => {
                assert_eq!(text, "mov (5) , (5)");
            }
            _ => panic!(),
        }
    }
}
