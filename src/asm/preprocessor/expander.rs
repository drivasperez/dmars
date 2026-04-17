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
    /// 1-indexed line in the original (outermost) `.red` source. Always
    /// `Some` for lines emitted while processing a real file — including
    /// FOR-body unrolls, which the expander shifts back into outer
    /// coordinates via `embed_offset`.
    pub source_line: Option<u32>,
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
    /// Synthetic placeholder used to bind labels to a specific
    /// instruction address without emitting an instruction. Carries no
    /// instruction; the encoder records `line.labels` against the
    /// current address counter, then advances nothing. Created by the
    /// FOR-header expansion when leading labels need to take the value
    /// of `line` at header time (mirrors pmars `blkfor`).
    LabelMarker,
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
    expand_with_predefined(source, blocks, tokens, lines, &PredefinedConstants::empty())
}

/// Like [`expand`], but pre-seeds the predefined-constant table. Caller
/// supplies e.g. `Config::predefined()` here so `CORESIZE`, `ROUNDS`, etc.
/// substitute textually in pass 1 (matching pmars's `addpredefs`).
pub fn expand_with_predefined<'s>(
    source: &'s str,
    blocks: &[Block],
    tokens: &[PToken],
    lines: &[PLine],
    predefined: &PredefinedConstants,
) -> PreprocessorResult<ExpandedProgram> {
    let mut expander = Expander::new(predefined, source);
    expander.process_blocks(source, tokens, lines, blocks)?;
    Ok(ExpandedProgram { lines: expander.output })
}

/// Walk `blocks` and yield every top-level EQU's `(name, body)`. Used as
/// a pre-pass over `process_blocks` so that forward references — code
/// referencing an EQU defined later — resolve correctly.
fn collect_equ_macros<'a>(
    source: &'a str,
    blocks: &'a [Block],
) -> impl Iterator<Item = (String, String)> + 'a {
    blocks.iter().filter_map(move |b| match b {
        Block::Equ { name, body, .. } => {
            Some((name.clone(), body.text(source).trim().to_string()))
        }
        _ => None,
    })
}

/// pMARS's predefined constants (`CORESIZE`, `ROUNDS`, …) as preformatted
/// decimal strings. Stored as a small `Vec<(&'static str, String)>` —
/// linear scan beats a `HashMap` at this size and we don't pay for the
/// hash table every `assemble_with()` call.
#[derive(Debug, Default)]
pub struct PredefinedConstants {
    entries: Vec<(&'static str, String)>,
}

impl PredefinedConstants {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Build from `(name, value)` pairs in any order. Names match
    /// pmars's `addpredefs` table (`CORESIZE`, `MAXPROCESSES`, …).
    pub fn from_pairs<I>(entries: I) -> Self
    where
        I: IntoIterator<Item = (&'static str, String)>,
    {
        Self { entries: entries.into_iter().collect() }
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }
}

struct Expander<'p, 's> {
    predefined: &'p PredefinedConstants,
    /// Outermost source text. Spans produced while expanding a FOR
    /// body refer to the body substring, not this; `embed_offset`
    /// below is how we translate them back.
    outer_source: &'s str,
    /// Labels accumulated from label-only lines waiting to be attached.
    pending_labels: Vec<String>,
    /// User-defined EQU bindings and FOR counters. Predefined constants
    /// (`CORESIZE` etc.) live in `predefined` to avoid re-hashing them per
    /// assembly. `CURLINE` is still stored here because it's refreshed
    /// per-block and changes per call.
    text_macros: HashMap<String, String>,
    output: Vec<ExpandedLine>,
    /// Set once we've emitted an `END` directive. Subsequent blocks are
    /// silently dropped — pmars treats `END` as a hard stop and ignores
    /// trailing content (e.g. email signatures embedded in `.red`
    /// posts to rec.games.corewar).
    end_seen: bool,
    /// Byte offset of the currently-active source slice inside
    /// `outer_source`. Zero at top level; bumped by `expand_embedded_source`
    /// to the body's origin when we re-run the pipeline on a FOR body.
    /// Stacks naturally (we save/restore on entry/exit) so nested FORs
    /// accumulate offsets correctly.
    embed_offset: u32,
}

impl<'p, 's> Expander<'p, 's> {
    fn new(predefined: &'p PredefinedConstants, outer_source: &'s str) -> Self {
        Self {
            predefined,
            outer_source,
            pending_labels: Vec::new(),
            text_macros: HashMap::new(),
            output: Vec::new(),
            end_seen: false,
            embed_offset: 0,
        }
    }

    /// Compute the 1-indexed outer-source line for a span whose
    /// coordinates are relative to the currently-active source slice.
    /// At top level this is the identity; inside a FOR body the span
    /// is shifted by `embed_offset` so it lands in outer_source.
    #[inline]
    fn source_line_for(&self, span: Span) -> Option<u32> {
        let outer_start = self.embed_offset.saturating_add(span.start);
        let outer_span = Span { start: outer_start, length: span.length };
        Some(outer_span.beginning(self.outer_source).line())
    }

    /// Look up a macro name, checking predefined constants first (rare but
    /// quick match-dispatch) and falling back to the user text-macro table.
    #[inline]
    fn lookup_macro(&self, name: &str) -> Option<&str> {
        if let Some(v) = self.predefined.lookup(name) {
            return Some(v);
        }
        self.text_macros.get(name).map(|s| s.as_str())
    }

    fn process_blocks(
        &mut self,
        source: &str,
        tokens: &[PToken],
        lines: &[PLine],
        blocks: &[Block],
    ) -> PreprocessorResult<()> {
        // Pre-pass: forward EQU references resolve correctly because
        // every Block::Equ's explicit name is registered up front,
        // before any code expansion. The main pass below still walks
        // each Block::Equ and runs `process_equ` to add pending-label
        // aliases — those are order-sensitive — but the explicit name
        // is already there and won't be redefined.
        self.text_macros.extend(collect_equ_macros(source, blocks));

        for block in blocks {
            if self.end_seen {
                break;
            }
            // pmars's trav2 substitutes `CURLINE` with the current emitted
            // instruction count each time it's seen. We approximate that by
            // refreshing the macro before every block — it's accurate for
            // code lines and FOR headers, which are the only places pmars
            // uses CURLINE in the corpus.
            self.text_macros
                .insert("CURLINE".to_string(), self.current_address().to_string());

            match block {
                Block::Code { line_idx, span } => {
                    self.process_code(source, tokens, lines, *line_idx as usize, *span)?;
                }
                Block::Equ { name, body, .. } => {
                    // Explicit name was registered in the pre-pass; we
                    // only need to add pending-label aliases here.
                    self.process_equ(source, name, body)?;
                }
                Block::For {
                    counter_name,
                    leading_labels,
                    count_expr,
                    header_span,
                    body_span,
                } => {
                    // Bind any FOR-header labels (e.g. `sdre` in
                    // `sdre fftr for 50`) to the current emit address
                    // *now*, before the body expands. pmars's blkfor
                    // does this by stamping `reftbl->value = line`. We
                    // synthesize a LabelMarker line carrying these
                    // labels — the encoder records them against the
                    // current address without advancing it. Important
                    // for FOR with count=0 plus EQU-on-next-line
                    // patterns (stillborn02): otherwise the labels
                    // would carry into pending and EQU would steal
                    // them, producing a circular alias.
                    let mut all_labels = std::mem::take(&mut self.pending_labels);
                    all_labels.extend(leading_labels.iter().cloned());
                    if !all_labels.is_empty() {
                        let source_line = self.source_line_for(*header_span);
                        self.output.push(ExpandedLine {
                            labels: all_labels,
                            content: ExpandedContent::LabelMarker,
                            span: *header_span,
                            source_line,
                        });
                    }
                    self.process_for(
                        source,
                        counter_name.as_deref(),
                        count_expr,
                        *body_span,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Number of emitted instructions so far — pmars's `line` counter.
    fn current_address(&self) -> i64 {
        self.output
            .iter()
            .filter(|l| matches!(l.content, ExpandedContent::Instruction { .. }))
            .count() as i64
    }

    /// Register an EQU binding. Every currently-pending label becomes an
    /// alias for this body alongside the explicit name, matching pMARS's
    /// `equtbl` (one `ref_st` with a `grp_st` chain of names).
    ///
    /// Tolerant of one specific re-registration: the explicit `name`
    /// may already exist (registered by the forward-reference pre-pass
    /// in `process_blocks`). Same-body re-registration is a no-op;
    /// different-body collisions are still errors. Pending-label
    /// aliases must be fresh.
    fn process_equ(&mut self, source: &str, name: &str, body: &PToken) -> PreprocessorResult<()> {
        let body_text = body.text(source).trim().to_string();
        let pending: Vec<String> = std::mem::take(&mut self.pending_labels);
        for alias in pending {
            if self
                .text_macros
                .insert(alias.clone(), body_text.clone())
                .is_some()
            {
                return Err(PreprocessorError::LabelRedefinition(alias));
            }
        }
        match self.text_macros.insert(name.to_string(), body_text.clone()) {
            None => Ok(()),
            Some(prior) if prior == body_text => Ok(()),
            Some(_) => Err(PreprocessorError::LabelRedefinition(name.to_string())),
        }
    }

    /// Evaluate the FOR count expression, then unroll the body that many
    /// times, binding the counter variable to the iteration index on each
    /// pass. pMARS counts from 1 (`blkfor: atbl->value = 1; ... <= result`)
    /// and formats the counter as `%02u` for textual substitution.
    fn process_for(
        &mut self,
        source: &str,
        counter_name: Option<&str>,
        count_expr: &[PToken],
        body_span: Span,
    ) -> PreprocessorResult<()> {
        let count = self.evaluate_count(source, count_expr)?;

        if count <= 0 {
            // pMARS behaviour (`blkfor`): count <= 0 increments `statefine`,
            // causing trav2 to swallow everything up to the matching ROF
            // without emitting anything. Pending labels stay pending.
            return Ok(());
        }

        let body_text = &source[body_span.range()];
        // `body_span.start` is relative to the current source slice;
        // `embed_offset` shifts that into outer coordinates. The sum
        // is where this body starts in `outer_source`, and every span
        // the embedded pipeline produces is relative to `body_text`,
        // so we add it on top of that origin to recover outer lines.
        let body_in_outer = self.embed_offset.saturating_add(body_span.start);
        for iter in 1..=count {
            let previous = counter_name
                .map(|name| (name.to_string(), self.text_macros.remove(name)));
            if let Some(name) = counter_name {
                self.text_macros
                    .insert(name.to_string(), format!("{:02}", iter));
            }

            self.expand_embedded_source(body_in_outer, body_text)?;

            if let Some((name, prior)) = previous {
                match prior {
                    Some(v) => {
                        self.text_macros.insert(name, v);
                    }
                    None => {
                        self.text_macros.remove(&name);
                    }
                }
            }
        }
        Ok(())
    }

    /// Re-run lex→normalise→block-build on an arbitrary slice of source
    /// text (typically a FOR body) and fold the resulting expanded lines
    /// into `self.output`. State (pending labels, text macros) threads
    /// through so EQUs defined inside the body are visible after and labels
    /// in the body attach to emitted instructions.
    /// Re-run lex→normalise→block-build on `source` (a FOR body
    /// substring) and fold the results into `self.output`. State
    /// (pending labels, text macros, embed_offset) threads through.
    /// `origin_in_outer` is the byte offset of `source` inside
    /// `outer_source` — spans produced here are relative to `source`
    /// and get shifted by this value in `source_line_for` so they
    /// resolve against the original file.
    fn expand_embedded_source(
        &mut self,
        origin_in_outer: u32,
        source: &str,
    ) -> PreprocessorResult<()> {
        use super::block_builder::build_blocks;
        use super::lexer::Lexer;
        use super::normalize::NormalizedWarriorFile;

        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        let saved = self.embed_offset;
        self.embed_offset = origin_in_outer;
        let result = self.process_blocks(source, &tokens, normalized.lines(), &blocks);
        self.embed_offset = saved;
        result
    }

    /// Evaluate the FOR count expression: render tokens, substitute text
    /// macros (EQUs and any enclosing counters), then hand off to arith_eval
    /// with an empty symbol table. Forward label references aren't
    /// supported — pMARS doesn't support them either, since `blkfor`
    /// evaluates the expression at definition time.
    fn evaluate_count(
        &self,
        source: &str,
        count_expr: &[PToken],
    ) -> PreprocessorResult<i64> {
        let substituted = self.render_and_expand_tokens(count_expr, source)?;
        let empty: HashMap<String, i64> = HashMap::new();
        crate::asm::preprocessor::evaluator::evaluate(&substituted, &empty)
            .map_err(|e| PreprocessorError::ExpressionError(format!("FOR count: {e}")))
    }

    fn process_code(
        &mut self,
        source: &str,
        tokens: &[PToken],
        lines: &[PLine],
        line_idx: usize,
        span: Span,
    ) -> PreprocessorResult<()> {
        let line = &lines[line_idx];
        let sem_tokens = &tokens
            [line.range.start..line.range.start + line.sem_end as usize];

        // Walk leading identifiers. In pmars any identifier that isn't a
        // keyword/opcode/pseudo-op becomes a label; colons are allowed but
        // optional. Labels may use `&` to splice macro values into the name
        // (e.g. inside a FOR loop, `a&i` becomes `a01`, `a02`, ...) — the
        // accumulator handles these chains by macro-expanding each
        // suffix and concatenating. Stops when it sees an opcode, a
        // pseudo-op name (ORG/END/PIN), any non-label token, OR an
        // identifier that resolves to a known macro (the macro body is
        // the instruction text — see `vm5.red`'s `d&y` standalone-macro
        // pattern).
        let mut idx = 0;
        let mut macro_instruction_start: Option<usize> = None;
        loop {
            if idx >= sem_tokens.len() {
                break;
            }
            let tok = &sem_tokens[idx];
            match tok.kind {
                PTokenKind::Ident => {
                    let name = tok.text(source);
                    if is_pseudo_op_name(name) {
                        break;
                    }
                    let start_idx = idx;
                    let mut label = name.to_string();
                    idx += 1;
                    // `&ident` concat suffixes: each subsequent ident is
                    // looked up as a macro and its value appended. If the
                    // suffix isn't a known macro, treat it as a literal
                    // (matches pmars's `trav2` behaviour).
                    while idx + 1 < sem_tokens.len()
                        && sem_tokens[idx].kind == PTokenKind::Ampersand
                        && sem_tokens[idx + 1].kind == PTokenKind::Ident
                    {
                        let suffix = sem_tokens[idx + 1].text(source);
                        match self.lookup_macro(suffix) {
                            Some(body) => label.push_str(body),
                            None => label.push_str(suffix),
                        }
                        idx += 2;
                    }
                    // If the resolved name is itself a macro and there
                    // are no more tokens after it, treat this ident as
                    // the instruction (its expansion is the line body).
                    // We don't trigger this when there are trailing
                    // operand tokens — `LABEL mov a,b` is still a label
                    // on a normal instruction even if LABEL happens to
                    // collide with a macro name.
                    if self.lookup_macro(&label).is_some() && idx == sem_tokens.len() {
                        macro_instruction_start = Some(start_idx);
                        break;
                    }
                    self.pending_labels.push(label);
                    // Consume a colon or comma if present — both are valid
                    // label separators per pmars.
                    if let Some(next) = sem_tokens.get(idx)
                        && matches!(next.kind, PTokenKind::Colon | PTokenKind::Comma)
                    {
                        idx += 1;
                    }
                }
                _ => break,
            }
        }

        // If we found a standalone macro reference, expand its body
        // directly into the line text. We don't go through
        // `render_and_expand_tokens` because that wraps every macro
        // expansion in `(...)` for safe expression nesting; here the
        // body is a whole instruction (e.g. `spl 0,1`) and the parens
        // would break opcode parsing.
        if let Some(start) = macro_instruction_start {
            // Re-resolve the chain name from the leading idents we
            // already consumed.
            let mut name = sem_tokens[start].text(source).to_string();
            let mut k = start + 1;
            while k + 1 < sem_tokens.len()
                && sem_tokens[k].kind == PTokenKind::Ampersand
                && sem_tokens[k + 1].kind == PTokenKind::Ident
            {
                let suffix = sem_tokens[k + 1].text(source);
                match self.lookup_macro(suffix) {
                    Some(body) => name.push_str(body),
                    None => name.push_str(suffix),
                }
                k += 2;
            }
            let body = self.lookup_macro(&name).expect("macro existed").to_string();
            let mut visit: Vec<String> = vec![name];
            let mut text = String::with_capacity(body.len());
            self.expand_text_into(&body, &mut visit, &mut text)?;
            let labels = std::mem::take(&mut self.pending_labels);
            let source_line = self.source_line_for(span);
            self.output.push(ExpandedLine {
                labels,
                content: ExpandedContent::Instruction { text },
                span,
                source_line,
            });
            return Ok(());
        }

        let rest = &sem_tokens[idx..];
        if rest.is_empty() {
            // Label-only line: hold labels for the next definer.
            return Ok(());
        }

        let first = &rest[0];
        match first.kind {
            PTokenKind::Opcode => {
                let text = self.render_and_expand_tokens(rest, source)?;
                let labels = std::mem::take(&mut self.pending_labels);
                let source_line = self.source_line_for(span);
                self.output.push(ExpandedLine {
                    labels,
                    content: ExpandedContent::Instruction { text },
                    span,
                    source_line,
                });
                Ok(())
            }
            PTokenKind::Ident => {
                // Could be a pseudo-opcode (ORG, END, PIN). Not an opcode —
                // opcodes are lexed as their own PTokenKind, so any Ident
                // here is either a pseudo-op or an unknown instruction.
                let name = first.text(source);
                match name.to_ascii_uppercase().as_str() {
                    "ORG" => self.emit_pseudo_op_unary(source, rest, span, |expr| {
                        ExpandedContent::Org { expr }
                    }),
                    "END" => {
                        let labels = std::mem::take(&mut self.pending_labels);
                        let expanded = self.render_and_expand_tokens(&rest[1..], source)?;
                        let trimmed = expanded.trim();
                        let expr = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        };
                        let source_line = self.source_line_for(span);
                        self.output.push(ExpandedLine {
                            labels,
                            content: ExpandedContent::End { expr },
                            span,
                            source_line,
                        });
                        self.end_seen = true;
                        Ok(())
                    }
                    "PIN" => self.emit_pseudo_op_unary(source, rest, span, |expr| {
                        ExpandedContent::Pin { expr }
                    }),
                    _ => {
                        // Macro-as-instruction (e.g. `d&y` after FOR
                        // expansion in vm5.red): expand the macro body
                        // and treat the result as the instruction text.
                        if self.lookup_macro(name).is_some() {
                            let text = self.render_and_expand_tokens(rest, source)?;
                            let labels = std::mem::take(&mut self.pending_labels);
                            let source_line = self.source_line_for(span);
                            self.output.push(ExpandedLine {
                                labels,
                                content: ExpandedContent::Instruction { text },
                                span,
                                source_line,
                            });
                            Ok(())
                        } else {
                            Err(PreprocessorError::ExpressionError(format!(
                                "Unknown instruction or pseudo-op: {}",
                                name
                            )))
                        }
                    }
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
        source: &str,
        rest: &[PToken],
        span: Span,
        build: impl FnOnce(String) -> ExpandedContent,
    ) -> PreprocessorResult<()> {
        let labels = std::mem::take(&mut self.pending_labels);
        let expanded = self.render_and_expand_tokens(&rest[1..], source)?;
        let expr_text = expanded.trim().to_string();
        let source_line = self.source_line_for(span);
        self.output.push(ExpandedLine {
            labels,
            content: build(expr_text),
            span,
            source_line,
        });
        Ok(())
    }

    /// Fused render + macro-expansion pass over a token slice. Writes
    /// directly into a fresh `String` with space-separated tokens;
    /// identifier tokens (optionally followed by a `&ident` concat
    /// chain) are looked up in the text-macro table and substituted in
    /// place. Recursive expansion of macro bodies still goes through
    /// `expand_text_into` since bodies are stored as text.
    fn render_and_expand_tokens(
        &self,
        tokens: &[PToken],
        source: &str,
    ) -> PreprocessorResult<String> {
        let mut out = String::with_capacity(tokens.len() * 4);
        let mut visit: Vec<String> = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if i > 0 {
                out.push(' ');
            }
            let tok = &tokens[i];
            if tok.kind != PTokenKind::Ident {
                out.push_str(tok.text(source));
                i += 1;
                continue;
            }

            // Ident: handle optional `&ident` concat chain, then look up
            // the resulting name. Borrow the head ident's text directly
            // when there's no chaining — the common case.
            let head_text = tok.text(source);
            let mut name_buf: Option<String> = None;
            i += 1;

            while i + 1 < tokens.len()
                && tokens[i].kind == PTokenKind::Ampersand
                && tokens[i + 1].kind == PTokenKind::Ident
            {
                let suffix = tokens[i + 1].text(source);
                let Some(body) = self.lookup_macro(suffix) else {
                    break;
                };
                let buf = name_buf.get_or_insert_with(|| String::from(head_text));
                buf.push_str(body);
                i += 2;
            }

            let lookup = name_buf.as_deref().unwrap_or(head_text);
            self.lookup_and_expand(lookup, &mut visit, &mut out)?;
        }
        Ok(out)
    }

    /// Recursively substitute macro references in `text`, appending to
    /// `out`. Operates on raw bytes — recursive macro-body expansion
    /// re-enters here.
    fn expand_text_into(
        &self,
        text: &str,
        visit: &mut Vec<String>,
        out: &mut String,
    ) -> PreprocessorResult<()> {
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if !is_ident_start(b) {
                out.push(b as char);
                i += 1;
                continue;
            }

            let head = read_ident_slice(text, &mut i);
            let mut name_buf: Option<String> = None;

            // Chain of `&ident` concat suffixes — see `trav2` in pmars
            // `asm.c`.
            loop {
                let save = i;
                skip_inline_ws(bytes, &mut i);
                let is_single_amp =
                    i < bytes.len() && bytes[i] == b'&' && bytes.get(i + 1) != Some(&b'&');
                if !is_single_amp {
                    i = save;
                    break;
                }
                i += 1;
                skip_inline_ws(bytes, &mut i);
                if i >= bytes.len() || !is_ident_start(bytes[i]) {
                    i = save;
                    break;
                }
                let next = read_ident_slice(text, &mut i);
                let Some(body) = self.lookup_macro(next) else {
                    i = save;
                    break;
                };
                let buf = name_buf.get_or_insert_with(|| String::from(head));
                buf.push_str(body);
            }

            let lookup = name_buf.as_deref().unwrap_or(head);
            self.lookup_and_expand(lookup, visit, out)?;
        }
        Ok(())
    }

    /// Shared tail of both expansion loops: take a resolved (post-`&`-
    /// chain) macro name, look it up, recursively expand its body
    /// wrapped in `(...)`, and detect circular EQU references via
    /// `visit`. If the name isn't a macro, write it through verbatim.
    fn lookup_and_expand(
        &self,
        lookup: &str,
        visit: &mut Vec<String>,
        out: &mut String,
    ) -> PreprocessorResult<()> {
        let Some(body) = self.lookup_macro(lookup) else {
            out.push_str(lookup);
            return Ok(());
        };
        if visit.iter().any(|v| v == lookup) {
            return Err(PreprocessorError::CircularEquDefinition(lookup.to_string()));
        }
        visit.push(lookup.to_string());
        // Clone body: borrow split between &self and &mut out.
        let body_owned = body.to_string();
        out.push('(');
        self.expand_text_into(&body_owned, visit, out)?;
        out.push(')');
        visit.pop();
        Ok(())
    }
}

fn read_ident_slice<'a>(text: &'a str, i: &mut usize) -> &'a str {
    let bytes = text.as_bytes();
    let start = *i;
    *i += 1;
    while *i < bytes.len() && is_ident_continue(bytes[*i]) {
        *i += 1;
    }
    &text[start..*i]
}

fn skip_inline_ws(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && (bytes[*i] == b' ' || bytes[*i] == b'\t') {
        *i += 1;
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_pseudo_op_name(name: &str) -> bool {
    // Deliberately kept narrow: `EQU`/`FOR`/`ROF` are their own lexer kinds,
    // so they never reach this check. `ASSERT` is embedded in comments and
    // handled elsewhere.
    matches!(name.to_ascii_uppercase().as_str(), "ORG" | "END" | "PIN")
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

    #[test]
    fn for_zero_skips_body() {
        // `for 0` is the canonical pmars block-comment idiom: contents
        // aren't parsed as instructions, they don't emit anything.
        let program = expand_source("for 0\nthis is garbage\nrof\nmov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 1);
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => assert_eq!(text, "mov 1 , 2"),
            _ => panic!(),
        }
    }

    #[test]
    fn for_unrolls_body() {
        let program = expand_source("for 3\nmov 0, 0\nrof\n").unwrap();
        assert_eq!(program.lines.len(), 3);
        for line in &program.lines {
            matches!(&line.content, ExpandedContent::Instruction { .. });
        }
    }

    #[test]
    fn for_counter_substitutes_with_two_digit_pad() {
        // pmars's `blkfor` formats the counter as `%02u`.
        let program = expand_source("i for 3\nmov i, 0\nrof\n").unwrap();
        assert_eq!(program.lines.len(), 3);
        let texts: Vec<&str> = program
            .lines
            .iter()
            .filter_map(|l| match &l.content {
                ExpandedContent::Instruction { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["mov (01) , 0", "mov (02) , 0", "mov (03) , 0"]);
    }

    #[test]
    fn for_count_evaluates_expression() {
        // pmars: count expression supports arithmetic, comparisons; `false`
        // comparisons evaluate to 0 and skip the body.
        let program = expand_source("for 2 > 3\nmov 0, 0\nrof\nmov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 1);
    }

    #[test]
    fn source_line_tracks_outer_source() {
        let program = expand_source("mov 1, 2\n; comment\nadd 3, 4\nend\n").unwrap();
        let lines: Vec<_> = program.lines.iter().map(|l| l.source_line).collect();
        // mov@1, add@3, end@4
        assert_eq!(lines, vec![Some(1), Some(3), Some(4)]);
    }

    #[test]
    fn source_line_tracks_through_for_expansion() {
        // `for 2` unrolls `mov 0, 0` (line 2) twice; the trailing
        // `mov 1, 2` is at line 4. Both FOR-expanded instructions
        // must report the FOR body's original source line.
        let program = expand_source("for 2\nmov 0, 0\nrof\nmov 1, 2\n").unwrap();
        assert_eq!(program.lines.len(), 3);
        assert_eq!(program.lines[0].source_line, Some(2));
        assert_eq!(program.lines[1].source_line, Some(2));
        assert_eq!(program.lines[2].source_line, Some(4));
    }

    #[test]
    fn source_line_tracks_through_nested_for() {
        // Outer FOR body has body offset in outer source; nested FOR
        // body offset is relative to that substring. Expander
        // accumulates offsets on entry to each embedded expansion.
        let program = expand_source(
            "for 2\nfor 2\nmov 0, 0\nrof\nrof\n",
        )
        .unwrap();
        // 2 × 2 = 4 instructions, all from line 3.
        assert_eq!(program.lines.len(), 4);
        for l in &program.lines {
            assert_eq!(l.source_line, Some(3));
        }
    }
}
