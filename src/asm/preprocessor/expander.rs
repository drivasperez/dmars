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
    /// `;assert <expr>` directives encountered in the source, with
    /// EQU and predefined-constant identifiers already substituted in.
    /// pMARS evaluates these *after* label resolution (so an assert can
    /// reference instruction labels by address), so we defer evaluation
    /// to the encoder rather than running it here.
    pub asserts: Vec<String>,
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
pub fn expand_with_predefined(
    source: &str,
    blocks: &[Block],
    tokens: &[PToken],
    lines: &[PLine],
    predefined: &PredefinedConstants,
) -> PreprocessorResult<ExpandedProgram> {
    let mut expander = Expander::new(predefined, source);
    expander.process_blocks(source, tokens, lines, blocks)?;
    // EQU table is fully populated now. Substitute EQU/predefined
    // identifiers into every `;assert` expression and stash the
    // resulting text for the encoder to evaluate (deferred so labels
    // are available — pmars's behaviour, since asserts can reference
    // instruction addresses).
    let asserts = expander.collect_asserts(source, tokens)?;
    Ok(ExpandedProgram {
        lines: expander.output,
        asserts,
    })
}

/// Walk `blocks` and yield every top-level EQU's `(name, body)`. Used as
/// a pre-pass over `process_blocks` so that forward references — code
/// referencing an EQU defined later — resolve correctly.
fn collect_equ_macros<'a>(
    source: &'a str,
    blocks: &'a [Block],
) -> impl Iterator<Item = (String, String)> + 'a {
    blocks.iter().filter_map(move |b| match b {
        Block::Equ { name, body, .. } => Some((name.clone(), body.text(source).trim().to_string())),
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
        Self {
            entries: entries.into_iter().collect(),
        }
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Safety bounds for expansion. Adversarial input can otherwise explode
/// via nested FORs (iteration counts multiply) or deep recursion.
#[derive(Debug, Clone, Copy)]
pub struct ExpanderLimits {
    /// Cap on total emitted [`ExpandedLine`]s. Primary defence against
    /// fan-out from nested FOR loops.
    pub max_output_lines: usize,
    /// Cap on `expand_embedded_source` recursion depth (FOR nesting).
    pub max_depth: usize,
}

impl ExpanderLimits {
    pub const DEFAULT_MAX_OUTPUT_LINES: usize = 10_000;
    pub const DEFAULT_MAX_DEPTH: usize = 64;

    pub fn from_env() -> Self {
        Self {
            max_output_lines: env_usize("DMARS_EXPANDER_MAX_LINES", Self::DEFAULT_MAX_OUTPUT_LINES),
            max_depth: env_usize("DMARS_EXPANDER_MAX_DEPTH", Self::DEFAULT_MAX_DEPTH),
        }
    }
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

struct Expander<'p, 's> {
    predefined: &'p PredefinedConstants,
    /// Outermost source text. Spans produced while expanding a FOR
    /// body refer to the body substring, not this; `embed_offset`
    /// below is how we translate them back.
    outer_source: &'s str,
    /// Labels accumulated from label-only lines waiting to be attached.
    pending_labels: Vec<String>,
    /// Names of every label that's already been bound to an emit
    /// address (via an instruction, a LabelMarker, or an EQU body).
    /// Used to detect redefinitions: pmars "ignores" a later EQU
    /// when its name is already a label, keeping the label's
    /// position; dmars rejects the input so callers see a clear
    /// error rather than picking one silently over the other.
    bound_names: std::collections::HashSet<String>,
    /// User-defined EQU bindings and FOR counters. Predefined constants
    /// (`CORESIZE` etc.) live in `predefined` to avoid re-hashing them per
    /// assembly. `CURLINE` is still stored here because it's refreshed
    /// per-block and changes per call.
    text_macros: HashMap<String, String>,
    /// Names of EQUs that have been *sequentially* processed (i.e. the
    /// `Block::Equ` has been seen by the main pass, not just
    /// pre-registered). The macro-instruction path consults this set
    /// instead of `text_macros` directly — otherwise a standalone
    /// ident appearing *before* its own EQU definition would expand
    /// against the pre-pass registration, while pmars (which does
    /// text substitution sequentially) emits nothing there.
    /// FOR counters and pending-label aliases also land here at the
    /// moment they become macros.
    equs_defined_so_far: std::collections::HashSet<String>,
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
    limits: ExpanderLimits,
    /// Current `expand_embedded_source` recursion depth (0 at top level).
    depth: usize,
    /// Running count of [`ExpandedContent::Instruction`] entries in `output`.
    /// Equals `output.iter().filter(...instruction...).count()` — maintained
    /// incrementally because `output` is append-only for instruction entries
    /// and CURLINE is read once per block (the scan was O(n²)).
    instruction_count: i64,
    /// Total FOR iterations executed so far, summed across all nested FORs.
    /// Per-FOR cap alone misses fan-out (52 × 8294 each passing their own
    /// check but blowing past any reasonable total); this catches it.
    total_for_iterations: usize,
}

impl<'p, 's> Expander<'p, 's> {
    /// Take the pending labels, flush their names into `bound_names`
    /// so later EQU processing can detect label-name collisions,
    /// and return the owned vec to the caller. Every site that was
    /// doing `self.take_pending_labels()` should use
    /// this — otherwise the bound-set drifts out of sync.
    ///
    /// Errors with `LabelRedefinition` if any pending label shares a
    /// name with something already bound (an earlier label on another
    /// instruction, or an EQU that previously aliased this name via
    /// the pending-labels-as-aliases path in `process_equ`). pmars
    /// reports "Ignored, redefinition of label 'X'" in the same shape;
    /// we return the error outright so the caller treats the input as
    /// malformed rather than silently producing a divergent listing.
    fn take_pending_labels(&mut self) -> PreprocessorResult<Vec<String>> {
        let labels = std::mem::take(&mut self.pending_labels);
        for name in &labels {
            if !self.bound_names.insert(name.clone()) || self.equs_defined_so_far.contains(name) {
                return Err(PreprocessorError::LabelRedefinition(name.clone()));
            }
        }
        Ok(labels)
    }

    fn new(predefined: &'p PredefinedConstants, outer_source: &'s str) -> Self {
        Self {
            predefined,
            outer_source,
            pending_labels: Vec::new(),
            bound_names: std::collections::HashSet::new(),
            text_macros: HashMap::new(),
            equs_defined_so_far: std::collections::HashSet::new(),
            output: Vec::new(),
            end_seen: false,
            embed_offset: 0,
            limits: ExpanderLimits::from_env(),
            depth: 0,
            instruction_count: 0,
            total_for_iterations: 0,
        }
    }

    /// Compute the 1-indexed outer-source line for a span whose
    /// coordinates are relative to the currently-active source slice.
    /// At top level this is the identity; inside a FOR body the span
    /// is shifted by `embed_offset` so it lands in outer_source.
    #[inline]
    fn source_line_for(&self, span: Span) -> Option<u32> {
        let outer_start = self.embed_offset.saturating_add(span.start);
        let outer_span = Span {
            start: outer_start,
            length: span.length,
        };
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
            if self.output.len() >= self.limits.max_output_lines {
                return Err(PreprocessorError::ExpansionBudgetExceeded(
                    self.limits.max_output_lines,
                ));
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
                    let mut all_labels = self.take_pending_labels()?;
                    all_labels.extend(leading_labels.iter().cloned());
                    // pmars's blkfor treats the *last* label before FOR
                    // (i.e. the one closest to the keyword) as the loop
                    // counter when no inline counter is present. Earlier
                    // labels stay as regular RLABELs bound to the emit
                    // address. In pmars this falls out of the symtbl
                    // LIFO chain — addsym prepends, so the most recently
                    // added label ends up at the head, and `forSymGr =
                    // addsym(symtbl->symn, NULL)` plucks it.
                    let effective_counter: Option<String> =
                        counter_name.clone().or_else(|| all_labels.pop());
                    if !all_labels.is_empty() {
                        let source_line = self.source_line_for(*header_span);
                        self.output.push(ExpandedLine {
                            labels: all_labels,
                            content: ExpandedContent::LabelMarker,
                            span: *header_span,
                            source_line,
                        });
                    }
                    self.process_for(source, effective_counter.as_deref(), count_expr, *body_span)?;
                }
            }
        }
        Ok(())
    }

    /// Number of emitted instructions so far — pmars's `line` counter.
    fn current_address(&self) -> i64 {
        debug_assert_eq!(
            self.instruction_count,
            self.output
                .iter()
                .filter(|l| matches!(l.content, ExpandedContent::Instruction { .. }))
                .count() as i64,
            "instruction_count drifted from output scan",
        );
        self.instruction_count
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
        // Collision with an earlier label binding: pmars's `symtbl`
        // path reports "Ignored, redefinition of label 'x'" and keeps
        // the label, discarding the EQU body silently. Match that:
        // remove any pre-pass registration of this name from
        // text_macros and fall through with the label binding intact.
        // Earlier versions of this check returned LabelRedefinition,
        // but that rejected inputs pmars accepts (e.g. a bare label
        // line followed by `label EQU body`) — causing fuzz
        // divergences in the other direction.
        if self.bound_names.contains(name) && !self.pending_labels.iter().any(|p| p == name) {
            self.text_macros.remove(name);
            return Ok(());
        }
        // Same collision, pending form: `d\n d EQU body\n`. Pending
        // `d` is a label-in-waiting; explicit `d EQU` would normally
        // both flush `d` as a label and register `d` as an EQU. pmars
        // keeps the label and discards the EQU. Handle it manually
        // here — `take_pending_labels` would itself error on the
        // pre-pass EQU registration (text_macros already has `d`).
        let label_shadows_equ = self.pending_labels.iter().any(|p| p == name);
        if label_shadows_equ {
            // Flush pending labels by hand. Keep the explicit EQU as
            // a macro (pmars lets the later standalone `name` expand
            // through the EQU body — see bug \#35 where `d\n d EQU
            // dJn 0,1\n d\n` emits one DJN from the last line). The
            // pre-pass already put `name` into `text_macros`; just
            // mark it sequentially defined now.
            let pending = std::mem::take(&mut self.pending_labels);
            for alias in &pending {
                if !self.bound_names.insert(alias.clone()) {
                    return Err(PreprocessorError::LabelRedefinition(alias.clone()));
                }
                if alias == name {
                    continue;
                }
                if self.equs_defined_so_far.contains(alias) {
                    return Err(PreprocessorError::LabelRedefinition(alias.clone()));
                }
                if self
                    .text_macros
                    .insert(alias.clone(), body_text.clone())
                    .is_some()
                {
                    return Err(PreprocessorError::LabelRedefinition(alias.clone()));
                }
                self.equs_defined_so_far.insert(alias.clone());
            }
            self.equs_defined_so_far.insert(name.to_string());
            return Ok(());
        }
        let pending: Vec<String> = self.take_pending_labels()?;
        for alias in pending {
            if self
                .text_macros
                .insert(alias.clone(), body_text.clone())
                .is_some()
            {
                return Err(PreprocessorError::LabelRedefinition(alias));
            }
            self.equs_defined_so_far.insert(alias);
        }
        self.equs_defined_so_far.insert(name.to_string());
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

        // A single FOR with a huge count + empty body can spin the
        // lex/normalise/block-build pipeline without ever growing `output`,
        // so the per-line budget alone doesn't catch it. Cap the count
        // against the same budget — if it exceeds that, either the body
        // emits and we'd trip the line budget anyway, or it doesn't and
        // the iteration is pathological.
        if (count as u64) > self.limits.max_output_lines as u64 {
            return Err(PreprocessorError::ExpansionBudgetExceeded(
                self.limits.max_output_lines,
            ));
        }

        let body_text = &source[body_span.range()];
        // `body_span.start` is relative to the current source slice;
        // `embed_offset` shifts that into outer coordinates. The sum
        // is where this body starts in `outer_source`, and every span
        // the embedded pipeline produces is relative to `body_text`,
        // so we add it on top of that origin to recover outer lines.
        let body_in_outer = self.embed_offset.saturating_add(body_span.start);
        for iter in 1..=count {
            self.total_for_iterations += 1;
            if self.total_for_iterations > self.limits.max_output_lines {
                return Err(PreprocessorError::ExpansionBudgetExceeded(
                    self.limits.max_output_lines,
                ));
            }
            let previous =
                counter_name.map(|name| (name.to_string(), self.text_macros.remove(name)));
            if let Some(name) = counter_name {
                self.text_macros
                    .insert(name.to_string(), format!("{:02}", iter));
                self.equs_defined_so_far.insert(name.to_string());
            }

            self.expand_embedded_source(body_in_outer, body_text)?;

            if let Some((name, prior)) = previous {
                match prior {
                    Some(v) => {
                        self.text_macros.insert(name, v);
                    }
                    None => {
                        self.text_macros.remove(&name);
                        self.equs_defined_so_far.remove(&name);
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

        if self.depth >= self.limits.max_depth {
            return Err(PreprocessorError::ExpansionDepthExceeded(
                self.limits.max_depth,
            ));
        }
        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        let saved = self.embed_offset;
        self.embed_offset = origin_in_outer;
        self.depth += 1;
        let result = self.process_blocks(source, &tokens, normalized.lines(), &blocks);
        self.depth -= 1;
        self.embed_offset = saved;
        result
    }

    /// Evaluate the FOR count expression: render tokens, substitute text
    /// macros (EQUs and any enclosing counters), then hand off to arith_eval
    /// with an empty symbol table. Forward label references aren't
    /// supported — pMARS doesn't support them either, since `blkfor`
    /// evaluates the expression at definition time.
    fn evaluate_count(&self, source: &str, count_expr: &[PToken]) -> PreprocessorResult<i64> {
        let substituted = self.render_and_expand_tokens(count_expr, source)?;
        let empty: HashMap<String, i64> = HashMap::new();
        crate::asm::preprocessor::evaluator::evaluate(&substituted, &empty)
            .map_err(|e| PreprocessorError::ExpressionError(format!("FOR count: {e}")))
    }

    /// Walk every comment token, pick out `;assert <expr>` lines, and
    /// produce a list of EQU-substituted expression strings ready for
    /// the encoder to evaluate. We don't evaluate here because pmars
    /// resolves asserts after labels are bound — an expression like
    /// `(dclear-bmb1) == 12` references instruction addresses that
    /// don't exist until the encoder pass.
    fn collect_asserts(&self, source: &str, tokens: &[PToken]) -> PreprocessorResult<Vec<String>> {
        let mut out = Vec::new();
        for tok in tokens {
            if tok.kind != PTokenKind::Comment {
                continue;
            }
            let text = tok.text(source);
            let after_semi = match text.strip_prefix(';') {
                Some(s) => s,
                None => continue,
            };
            let trimmed = after_semi.trim_start();
            let rest = match strip_keyword_ci(trimmed, "assert") {
                Some(r) => r,
                None => continue,
            };
            // Word-boundary check: `assert` must be followed by
            // whitespace or end-of-comment, not by an identifier
            // continuation (so `;asserts` doesn't trigger).
            match rest.chars().next() {
                None => {}
                Some(c) if c.is_whitespace() => {}
                _ => continue,
            }
            // pmars's eval_expr stops at `;`, so an inline trailing
            // comment after the assert expression is dropped.
            let expr = rest.split(';').next().unwrap_or("").trim();
            if expr.is_empty() {
                // Bare `;assert` with no expression — pmars treats this
                // as a missing-expression error. Match by failing.
                return Err(PreprocessorError::AssertEvaluatedFalse {
                    expr: String::new(),
                });
            }

            // Substitute EQU and predefined identifiers into the
            // expression text. Labels stay literal — they get resolved
            // by the encoder.
            let mut substituted = String::with_capacity(expr.len());
            let mut visit: Vec<String> = Vec::new();
            self.expand_text_into(expr, &mut visit, &mut substituted)?;
            out.push(substituted);
        }
        Ok(out)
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
        let sem_tokens = &tokens[line.range.start..line.range.start + line.sem_end as usize];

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
                    //
                    // The expanded body must itself start with a valid
                    // Redcode opcode (followed by whitespace, `.`, or
                    // end). If the substitution produces something like
                    // `d1+00!+0+0==542,+8` whose first alphabetic run
                    // (`d`) isn't an opcode, pmars's parser treats it
                    // as a label expression and emits no instruction —
                    // so neither do we. This boundary check (bug \#32)
                    // subsumes the earlier `!bound_names.contains(...)`
                    // guard: `SPL2`-style pseudo-opcode bodies are now
                    // rejected by the opcode validator, so we don't
                    // need a separate check for the label-alias case
                    // (bug \#34) to avoid the old false-positive.
                    //
                    // `equs_defined_so_far` gates forward references:
                    // pmars processes text substitution sequentially, so
                    // `d\n d EQU dJn 0,1\n d\n` emits only from the
                    // second `d` — the first one appears before the EQU
                    // and stays a plain pending label. Our pre-pass
                    // puts `d` in text_macros from the start; this
                    // second gate makes the macro-instruction path wait
                    // until the sequential processor has actually seen
                    // the definition (bug \#35).
                    if self.lookup_macro(&label).is_some()
                        && idx == sem_tokens.len()
                        && self.macro_name_is_sequentially_defined(&label)
                        && self.expansion_starts_with_opcode(&label)
                    {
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
            let labels = self.take_pending_labels()?;
            let source_line = self.source_line_for(span);
            self.output.push(ExpandedLine {
                labels,
                content: ExpandedContent::Instruction { text },
                span,
                source_line,
            });
            self.instruction_count += 1;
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
                let labels = self.take_pending_labels()?;
                let source_line = self.source_line_for(span);
                self.output.push(ExpandedLine {
                    labels,
                    content: ExpandedContent::Instruction { text },
                    span,
                    source_line,
                });
                self.instruction_count += 1;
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
                        let labels = self.take_pending_labels()?;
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
                            let labels = self.take_pending_labels()?;
                            let source_line = self.source_line_for(span);
                            self.output.push(ExpandedLine {
                                labels,
                                content: ExpandedContent::Instruction { text },
                                span,
                                source_line,
                            });
                            self.instruction_count += 1;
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
        let labels = self.take_pending_labels()?;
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
        // Surround body with spaces rather than parentheses. pmars's
        // trav2 substitutes EQU bodies textually without adding any
        // grouping — `st equ 8-11` followed by `st*3` expands to
        // `8-11*3` → 8-(11*3) = -25, not `(8-11)*3` = -9. Wrapping
        // in parens changes the arithmetic and diverges from pmars.
        // Single spaces are what pmars emits between tokens in its
        // expansion buffer anyway; they're safe for tokenisation but
        // leave operator precedence alone. Corpus warriors that need
        // the grouping already parenthesise their own bodies (e.g.
        // `fi equ (175*11-3993)`).
        out.push(' ');
        self.expand_text_into(&body_owned, visit, out)?;
        out.push(' ');
        visit.pop();
        Ok(())
    }

    /// Whether a macro name has been *sequentially* defined — i.e. the
    /// main pass has reached its `Block::Equ` (or its FOR-counter
    /// binding, or the EQU-flush that aliased it from pending labels).
    /// Predefined constants (`CORESIZE`, etc.) also count.
    ///
    /// The forward-reference pre-pass puts every EQU in `text_macros`
    /// up front so operand expressions resolve across definition
    /// order. That's not what pmars does for *text substitution*: its
    /// trav2 only substitutes names that are already in `equtbl` at
    /// the current token, which means a standalone ident appearing
    /// before its own EQU definition stays a label. The
    /// macro-instruction path consults this set in addition to
    /// `lookup_macro` so we match that ordering.
    fn macro_name_is_sequentially_defined(&self, name: &str) -> bool {
        self.predefined.lookup(name).is_some() || self.equs_defined_so_far.contains(name)
    }

    /// Fully expand the macro body for `name` (following `&`-chains and
    /// nested macros) and return true iff the result begins with a
    /// valid Redcode opcode *followed by whitespace, `.`, or end of
    /// body*. Used to suppress the macro-instruction path on EQU
    /// bodies that substitute to a label-like expression (e.g.
    /// `d equ d1+...`) — pmars emits no instruction for those, so we
    /// shouldn't either.
    ///
    /// The trailing-boundary check matters for opcode-like prefixes
    /// followed by digits (`JMP8`): dmars's opcode extraction strips
    /// the alphabetic prefix and treats `JMP` as opcode / `8` as
    /// operand, but pmars requires whitespace between opcode and
    /// operand and emits no instruction. A modifier (`.B`, `.I`) is
    /// also a valid continuation (`JMP.B8` is still odd but the
    /// modifier can abut the opcode in pmars).
    fn expansion_starts_with_opcode(&self, name: &str) -> bool {
        let Some(body) = self.lookup_macro(name) else {
            return false;
        };
        let body = body.to_string();
        let mut visit = vec![name.to_string()];
        let mut expanded = String::with_capacity(body.len());
        if self
            .expand_text_into(&body, &mut visit, &mut expanded)
            .is_err()
        {
            return false;
        }
        let trimmed = expanded.trim_start();
        let first_alpha: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        if first_alpha.is_empty() {
            return false;
        }
        if crate::sim::cell::Op::parse(&first_alpha.to_ascii_uppercase()).is_none() {
            return false;
        }
        // Boundary after the opcode chars: whitespace, `.` (modifier
        // separator), or end of body. A digit or letter means the
        // prefix happens to spell an opcode but the full token is
        // something else (`JMPer`, `JMP8`).
        let rest = &trimmed[first_alpha.len()..];
        rest.is_empty()
            || rest
                .chars()
                .next()
                .map(|c| c.is_ascii_whitespace() || c == '.')
                .unwrap_or(true)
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

/// If `text` starts with `keyword` (ASCII case-insensitive), return the
/// remainder; otherwise return None. Used by `;assert` detection so
/// `;ASSERT`, `;Assert`, and `;assert` all dispatch the same way.
fn strip_keyword_ci<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let head = text.get(..keyword.len())?;
    if head.eq_ignore_ascii_case(keyword) {
        Some(&text[keyword.len()..])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::{
        block_builder::build_blocks, lexer::Lexer, normalize::NormalizedWarriorFile,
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
                // Body "5" substitutes textually (pmars parity); a space
                // wraps the insertion for token separation, no grouping.
                assert_eq!(text, "mov  5  ,  5 ");
            }
            other => panic!("expected instruction, got {other:?}"),
        }
    }

    #[test]
    fn equ_recursive_substitution() {
        let program = expand_source("A equ 1\nB equ A+A\nmov B, 0\n").unwrap();
        match &program.lines[0].content {
            ExpandedContent::Instruction { text } => {
                assert_eq!(text, "mov   1 + 1   , 0");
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
                assert_eq!(text, "mov   5 +1  , 0");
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
                assert_eq!(text, "mov  5  ,  5 ");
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
        assert_eq!(texts, vec!["mov  01  , 0", "mov  02  , 0", "mov  03  , 0"]);
    }

    #[test]
    fn label_on_line_before_for_becomes_counter() {
        // pmars's `blkfor` pulls the most-recent pending label off
        // symtbl (LIFO) and uses it as the loop counter — so a label
        // on the line just before `FOR` behaves identically to the
        // inline `label FOR` form. Differential-fuzz regression.
        let program = expand_source("i\nfor 3\nmov i, 0\nrof\n").unwrap();
        let texts: Vec<&str> = program
            .lines
            .iter()
            .filter_map(|l| match &l.content {
                ExpandedContent::Instruction { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["mov  01  , 0", "mov  02  , 0", "mov  03  , 0"]);
    }

    #[test]
    fn for_counter_is_last_label_earlier_labels_bind_to_emit_address() {
        // Two labels before FOR: the last one (closest to `for`) is
        // the counter; earlier ones are regular labels anchored at the
        // first emitted instruction. Matches pmars's `SPL $0, $1` —
        // x = 0 (regular, resolves to emit address), y = 1 (counter,
        // iteration value).
        let program = expand_source("x\ny\nfor 2\nspl x, y\nrof\nend\n").unwrap();
        // First emitted instruction: 'spl (00) , (01)' with the counter
        // substituted, and `x` bound to the LabelMarker before it.
        let first_instr_text = program
            .lines
            .iter()
            .find_map(|l| match &l.content {
                ExpandedContent::Instruction { text } => Some(text.as_str()),
                _ => None,
            })
            .unwrap();
        assert_eq!(first_instr_text, "spl x ,  01 ");
        // And `x` must appear as a label on some earlier line (LabelMarker)
        // so the encoder can resolve `spl x, ...` to the emit address.
        assert!(
            program
                .lines
                .iter()
                .any(|l| l.labels.iter().any(|lab| lab == "x")),
            "expected `x` to be bound as a regular label before the FOR"
        );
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
        let program = expand_source("for 2\nfor 2\nmov 0, 0\nrof\nrof\n").unwrap();
        // 2 × 2 = 4 instructions, all from line 3.
        assert_eq!(program.lines.len(), 4);
        for l in &program.lines {
            assert_eq!(l.source_line, Some(3));
        }
    }
}
