//! Encoder: turn an `ExpandedProgram` into a `ListingOutput` matching the
//! canonical pmars `-A` shape.
//!
//! Two linear passes:
//!   1. walk every expanded line, assign each label an address (only
//!      instruction lines advance the address counter).
//!   2. walk again, parsing each instruction text into opcode + modifier +
//!      two (mode, expression) operands. Expressions are evaluated against
//!      the symbol table; label references resolve relative to the current
//!      instruction's address (pmars does the same in `trav2`). The result
//!      is normalised mod CORESIZE and then denormalised for display,
//!      matching pmars's `disasm.c` formatting.

use std::collections::HashMap;

use crate::asm::{
    listing::{Instruction, ListingOutput, OrgTarget},
    preprocessor::{
        evaluator::{self, EvalError, Symbols},
        expander::{ExpandedContent, ExpandedLine, ExpandedProgram},
    },
};

/// Assembler configuration. Fields mirror pmars's predefined-constant
/// table (see `addpredefs` in `asm.c`); values default to the same numbers
/// pmars ships with so compatibility is the out-of-the-box behaviour.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub core_size: i64,
    pub max_processes: i64,
    pub max_cycles: i64,
    pub max_length: i64,
    pub min_distance: i64,
    pub version: i64,
    pub warriors: i64,
    pub rounds: i64,
    pub read_limit: i64,
    pub write_limit: i64,
    pub pspace_size: i64,
    /// Enforce ICWS'88 restrictions (pmars `-8`). Purely a parse-time
    /// tightening: banned opcodes, banned addressing modes, no
    /// explicit instruction modifiers, no ORG/PIN, plus per-opcode
    /// operand-mode rules. Since the '94 defaults our encoder picks
    /// match '88 semantics, the simulator needs no changes.
    pub icws88: bool,
}

impl Default for Config {
    fn default() -> Self {
        let core_size = 8000;
        Self {
            core_size,
            max_processes: 8000,
            max_cycles: 80000,
            max_length: 100,
            min_distance: 100,
            // pmars 0.9.4 → 94
            version: 94,
            warriors: 2,
            // Oracle harness runs pmars with `-r 2`, so match to keep
            // ROUNDS-dependent warriors (e.g. pspace.red) in agreement.
            rounds: 2,
            read_limit: core_size,
            write_limit: core_size,
            pspace_size: core_size / 16,
            icws88: false,
        }
    }
}

impl Config {
    /// Snapshot the config as a `PredefinedConstants` — the predefined
    /// constants pmars's `addpredefs` exposes, but stored as a compact
    /// fixed-shape struct rather than a HashMap so we don't rebuild it on
    /// every assembly.
    pub fn predefined(&self) -> crate::asm::preprocessor::expander::PredefinedConstants {
        use crate::asm::preprocessor::expander::PredefinedConstants;
        PredefinedConstants::from_pairs([
            ("CORESIZE", self.core_size.to_string()),
            ("MAXPROCESSES", self.max_processes.to_string()),
            ("MAXCYCLES", self.max_cycles.to_string()),
            ("MAXLENGTH", self.max_length.to_string()),
            ("MINDISTANCE", self.min_distance.to_string()),
            ("VERSION", self.version.to_string()),
            ("WARRIORS", self.warriors.to_string()),
            ("ROUNDS", self.rounds.to_string()),
            ("READLIMIT", self.read_limit.to_string()),
            ("WRITELIMIT", self.write_limit.to_string()),
            ("PSPACESIZE", self.pspace_size.to_string()),
        ])
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("label redefinition: '{0}'")]
    LabelRedefinition(String),
    #[error("missing opcode in instruction: '{0}'")]
    MissingOpcode(String),
    #[error("evaluating expression '{expr}': {source}")]
    Expression { expr: String, source: EvalError },
    /// ICWS'88 mode rejected the construct. Mirrors pmars `M88ERR`
    /// (unsupported '94 feature) and `F88ERR` (legal '94 opcode with
    /// operand modes not valid in '88).
    #[error("ICWS'88 mode: {0}")]
    Icws88(String),
    /// `;assert <expr>` evaluated to 0 against the post-resolution
    /// symbol table. pmars rejects warriors whose asserts fail.
    #[error("Assertion failed: ;assert {0}")]
    AssertEvaluatedFalse(String),
    /// Warrior exceeds the configured MAXLENGTH. pmars's `asm.c`
    /// raises "Too many instructions" and rejects the warrior.
    #[error("Too many instructions ({count} > MAXLENGTH={limit})")]
    TooManyInstructions { count: usize, limit: usize },
}

pub fn encode(program: &ExpandedProgram, config: Config) -> Result<ListingOutput, EncodeError> {
    let symbols = collect_labels(program, &config)?;
    check_asserts(program, &symbols)?;
    let listing = emit_listing(program, &symbols, config)?;
    // pmars enforces MAXLENGTH after the listing is built — too-long
    // warriors raise `Too many instructions (about N more)` from
    // `asm.c`'s post-emission check. Mirror that.
    if listing.instructions.len() > config.max_length as usize {
        return Err(EncodeError::TooManyInstructions {
            count: listing.instructions.len(),
            limit: config.max_length as usize,
        });
    }
    Ok(listing)
}

/// Evaluate every `;assert` expression collected during expansion
/// against the resolved symbol table. pMARS treats a 0 result as a
/// fatal error; literal-overflow / unknown-symbol results match
/// pMARS's `eval_expr` defaults (warning-with-truthy-fallback,
/// `0`-for-missing-symbols respectively).
fn check_asserts(
    program: &ExpandedProgram,
    symbols: &HashMap<String, i64>,
) -> Result<(), EncodeError> {
    use crate::asm::preprocessor::evaluator::{EvalError, evaluate};
    for expr in &program.asserts {
        let value = match evaluate(expr, symbols) {
            Ok(v) => v,
            // pMARS's symtbl returns 0 for missing identifiers; an
            // assertion that references a name unknown to *both* the
            // EQU table and the label table evaluates to 0 → fail.
            Err(EvalError::UnknownSymbol(_)) | Err(EvalError::UnboundRegister(_)) => 0,
            // pMARS warns on literal overflow but doesn't reject the
            // assertion; match by treating it as truthy.
            Err(EvalError::InvalidNumber(_)) | Err(EvalError::Overflow) => 1,
            Err(e) => {
                return Err(EncodeError::Expression {
                    expr: expr.clone(),
                    source: e,
                });
            }
        };
        if value == 0 {
            return Err(EncodeError::AssertEvaluatedFalse(expr.clone()));
        }
    }
    Ok(())
}

fn collect_labels(
    program: &ExpandedProgram,
    _config: &Config,
) -> Result<HashMap<String, i64>, EncodeError> {
    let mut symbols: HashMap<String, i64> = HashMap::new();
    let mut address: i64 = 0;
    for line in &program.lines {
        for label in &line.labels {
            if symbols.insert(label.clone(), address).is_some() {
                return Err(EncodeError::LabelRedefinition(label.clone()));
            }
        }
        if matches!(line.content, ExpandedContent::Instruction { .. }) {
            address += 1;
        }
    }
    Ok(symbols)
}

fn emit_listing(
    program: &ExpandedProgram,
    symbols: &HashMap<String, i64>,
    config: Config,
) -> Result<ListingOutput, EncodeError> {
    let mut listing = ListingOutput::default();
    let mut address: i64 = 0;

    for line in &program.lines {
        match &line.content {
            ExpandedContent::Instruction { text } => {
                let inst = encode_instruction(line, text, address, symbols, config)?;
                listing.instructions.push(inst);
                address += 1;
            }
            ExpandedContent::Org { expr } => {
                if config.icws88 {
                    // asm.c:1481 — ORG is rejected in '88; entry points
                    // come only from `END`.
                    return Err(EncodeError::Icws88(
                        "ORG directive not allowed in ICWS'88 (use END for entry point)".into(),
                    ));
                }
                let value = eval_absolute(expr, symbols, config)?;
                listing.org = Some(OrgTarget::Numeric(value));
            }
            ExpandedContent::End { expr } => {
                if let Some(expr_text) = expr {
                    let value = eval_absolute(expr_text, symbols, config)?;
                    // Per pmars: END's operand is an entry-point expression,
                    // not a separate concept. It overrides any ORG set earlier.
                    listing.org = Some(OrgTarget::Numeric(value));
                }
                break;
            }
            ExpandedContent::Pin { expr } => {
                if config.icws88 {
                    // asm.c:1481 — PIN is a PSPACE extension, '94-only.
                    return Err(EncodeError::Icws88(
                        "PIN directive not allowed in ICWS'88".into(),
                    ));
                }
                // pmars stores PIN as `pSpaceIDNumber` without modular
                // wrap (asm.c:1488 comment "not an address, no wrap"),
                // so evaluate raw rather than via eval_absolute.
                let value =
                    evaluator::evaluate(expr, symbols).map_err(|e| EncodeError::Expression {
                        expr: expr.clone(),
                        source: e,
                    })?;
                listing.pin = Some(value);
            }
            ExpandedContent::LabelMarker => {
                // Pure label binding (set by FOR header expansion).
                // Labels were already recorded by `collect_labels`.
            }
        }
    }

    // pmars always emits an ORG line; omitting both ORG and END leaves the
    // entry at address 0. Mirror that so warriors without directives
    // round-trip identically.
    if listing.org.is_none() && !listing.instructions.is_empty() {
        listing.org = Some(OrgTarget::Numeric(0));
    }

    Ok(listing)
}

fn encode_instruction(
    line: &ExpandedLine,
    text: &str,
    address: i64,
    symbols: &HashMap<String, i64>,
    config: Config,
) -> Result<Instruction, EncodeError> {
    let mut parsed = parse_instruction(text)?;

    // Single-operand form. pmars (asm.c ~1304) shifts or zero-fills depending
    // on opcode before evaluating, so we emulate that textually here.
    if parsed.b_expr.trim().is_empty() {
        fill_single_operand(&mut parsed);
    }

    // ICWS'88 gating: reject anything pmars's `-8` would reject. Run
    // against the pre-default-modifier form so an explicit `.F` is a
    // violation while a missing modifier (which we'll default below)
    // is legal.
    if config.icws88 {
        validate_icws88_instruction(
            &parsed.opcode,
            parsed.a_mode,
            parsed.b_mode,
            parsed.modifier.is_some(),
        )?;
    }

    let a_value = eval_relative(&parsed.a_expr, symbols, address, config)?;
    let b_value = eval_relative(&parsed.b_expr, symbols, address, config)?;

    let modifier = parsed
        .modifier
        .unwrap_or_else(|| {
            default_modifier(&parsed.opcode, parsed.a_mode, parsed.b_mode).to_string()
        })
        .to_ascii_uppercase();

    Ok(Instruction {
        label: line.labels.first().cloned(),
        opcode: parsed.opcode.to_ascii_uppercase(),
        modifier,
        a_mode: parsed.a_mode,
        a_value,
        b_mode: parsed.b_mode,
        b_value,
        source_line: line.source_line,
    })
}

/// Enforce pmars's `-8` rules on a parsed instruction. Centralises
/// every `SWITCH_8` check from `asm.c`: banned opcodes (M88ERR),
/// banned addressing modes (`* { } >`), illegal explicit modifiers,
/// and per-opcode operand-mode rules (F88ERR).
fn validate_icws88_instruction(
    opcode: &str,
    a_mode: char,
    b_mode: char,
    has_explicit_modifier: bool,
) -> Result<(), EncodeError> {
    let op = opcode.to_ascii_uppercase();

    // No explicit modifiers in '88 — defaults only.
    if has_explicit_modifier {
        return Err(EncodeError::Icws88(format!(
            "'.{{modifier}}' not allowed in ICWS'88 (opcode: {op})"
        )));
    }

    // '94-only addressing modes: indirect A-mode (`*`), B-decrement
    // (`{`), B-increment (`}`), A-postincrement (`>` — asm.c groups
    // postinc with these rather than with predec).
    for &m in &[a_mode, b_mode] {
        if matches!(m, '*' | '{' | '}' | '>') {
            return Err(EncodeError::Icws88(format!(
                "addressing mode '{m}' not allowed in ICWS'88 (opcode: {op})"
            )));
        }
    }

    match op.as_str() {
        // Opcodes added after '88.
        "MUL" | "DIV" | "MOD" | "SEQ" | "SNE" | "NOP" | "LDP" | "STP" => {
            Err(EncodeError::Icws88(format!("opcode '{op}' not in ICWS'88")))
        }
        "DAT" => {
            // asm.c:1326 — DAT operands must both be `#` or `<`.
            if !matches!(a_mode, '#' | '<') || !matches!(b_mode, '#' | '<') {
                Err(EncodeError::Icws88(
                    "DAT operands must be '#' or '<' in ICWS'88".into(),
                ))
            } else {
                Ok(())
            }
        }
        "MOV" | "ADD" | "SUB" | "CMP" => {
            // asm.c:1333 — B-operand cannot be immediate.
            if b_mode == '#' {
                Err(EncodeError::Icws88(format!(
                    "{op} B-operand may not be '#' in ICWS'88"
                )))
            } else {
                Ok(())
            }
        }
        "JMP" | "JMZ" | "JMN" | "DJN" | "SPL" => {
            // asm.c:1342 — A-operand cannot be immediate.
            if a_mode == '#' {
                Err(EncodeError::Icws88(format!(
                    "{op} A-operand may not be '#' in ICWS'88"
                )))
            } else {
                Ok(())
            }
        }
        // Unknown opcode — let the rest of the encoder deal with it.
        _ => Ok(()),
    }
}

/// Default second operand when source only supplies one. pmars's rules:
///   * DAT: move the supplied operand into the B-field; A becomes `#0`.
///   * JMP / SPL / NOP: B becomes `$0`.
///   * Everything else: the assembler errors in pmars (`NOPERR`). We leave
///     the fields empty-ish and let expression evaluation surface the issue.
fn fill_single_operand(parsed: &mut ParsedInstruction) {
    match parsed.opcode.to_ascii_uppercase().as_str() {
        "DAT" => {
            parsed.b_mode = parsed.a_mode;
            parsed.b_expr = std::mem::take(&mut parsed.a_expr);
            parsed.a_mode = '#';
            parsed.a_expr = "0".to_string();
        }
        "JMP" | "SPL" | "NOP" => {
            parsed.b_mode = '$';
            parsed.b_expr = "0".to_string();
        }
        _ => {
            // Leaving b_expr empty will trip the expression evaluator with
            // a clear error — good enough until we wire up proper diagnostics.
        }
    }
}

#[derive(Debug)]
struct ParsedInstruction {
    opcode: String,
    modifier: Option<String>,
    a_mode: char,
    a_expr: String,
    b_mode: char,
    b_expr: String,
}

fn parse_instruction(text: &str) -> Result<ParsedInstruction, EncodeError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(EncodeError::MissingOpcode(text.to_string()));
    }

    // Opcode: leading alphabetic chars only. Stops at any non-alpha (space,
    // `.`, a sigil, etc.).
    let opcode_end = trimmed
        .char_indices()
        .find(|(_, c)| !c.is_ascii_alphabetic())
        .map(|(i, _)| i)
        .unwrap_or(trimmed.len());
    let opcode = trimmed[..opcode_end].to_string();
    if opcode.is_empty() {
        return Err(EncodeError::MissingOpcode(text.to_string()));
    }
    let mut rest = trimmed[opcode_end..].trim_start();

    // Optional modifier: `.` (after arbitrary whitespace) then 1–2 alpha.
    // The expander renders tokens space-separated, so `sub.f` comes through
    // as `sub . f` — tolerate both formats.
    let modifier = if let Some(stripped) = rest.strip_prefix('.') {
        let after_dot = stripped.trim_start();
        let mod_end = after_dot
            .char_indices()
            .find(|(_, c)| !c.is_ascii_alphabetic())
            .map(|(i, _)| i)
            .unwrap_or(after_dot.len());
        let modifier = after_dot[..mod_end].to_string();
        rest = &after_dot[mod_end..];
        Some(modifier)
    } else {
        None
    };

    let operands = rest.trim();
    let (a_part, b_part) = split_top_level_comma(operands);
    let (a_mode, a_expr) = split_mode_and_expr(a_part);
    let (b_mode, b_expr) = if b_part.trim().is_empty() {
        ('$', String::new())
    } else {
        split_mode_and_expr(b_part)
    };

    if expr_has_embedded_sigil(&a_expr) || expr_has_embedded_sigil(&b_expr) {
        return Err(EncodeError::MissingOpcode(format!(
            "stray addressing-mode sigil in operand (missing comma?): {text}"
        )));
    }

    Ok(ParsedInstruction {
        opcode,
        modifier,
        a_mode,
        a_expr,
        b_mode,
        b_expr,
    })
}

fn split_top_level_comma(s: &str) -> (&str, &str) {
    let mut depth: i32 = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth <= 0 => return (&s[..i], &s[i + 1..]),
            _ => {}
        }
    }
    (s, "")
}

fn split_mode_and_expr(s: &str) -> (char, String) {
    let trimmed = s.trim_start();
    let mut chars = trimmed.chars();
    if let Some(ch) = chars.next()
        && matches!(ch, '#' | '$' | '@' | '<' | '>' | '*' | '{' | '}')
    {
        return (ch, chars.as_str().trim().to_string());
    }
    // No explicit mode sigil: direct (`$`) is the pmars default.
    ('$', trimmed.trim().to_string())
}

/// True if the operand expression body contains a stray mode sigil
/// (e.g. `0 #0` arising from a missing comma in `dat #0 #0`). pmars
/// rejects this with "Improper placement of '#'"; dmars used to
/// silently keep only the first number.
///
/// Only `#`, `@`, `{`, `}` qualify — those are mode-sigil-only.
/// `<`, `>`, `*` are dual-purpose (also comparison / multiplication
/// operators), so they can legitimately appear inside expressions.
fn expr_has_embedded_sigil(expr: &str) -> bool {
    expr.chars().any(|c| matches!(c, '#' | '@' | '{' | '}'))
}

/// Default-modifier rules per ICWS'94 (see pmars asm.c ~line 1374).
fn default_modifier(opcode: &str, a_mode: char, b_mode: char) -> &'static str {
    match opcode.to_ascii_uppercase().as_str() {
        "DAT" | "NOP" => "F",
        "MOV" | "CMP" | "SEQ" | "SNE" => {
            if a_mode == '#' {
                "AB"
            } else if b_mode == '#' {
                "B"
            } else {
                "I"
            }
        }
        "ADD" | "SUB" | "MUL" | "DIV" | "MOD" => {
            if a_mode == '#' {
                "AB"
            } else if b_mode == '#' {
                "B"
            } else {
                "F"
            }
        }
        "SLT" | "LDP" | "STP" if a_mode == '#' => "AB",
        // JMP, JMZ, JMN, DJN, SPL, and anything else default to B.
        _ => "B",
    }
}

/// Normalise a signed value to the [0, core_size) range that pmars stores
/// internally. Equivalent to `((value % core) + core) % core` in rust's
/// defined-sign modulo.
fn normalize(value: i64, core_size: i64) -> i64 {
    let v = value % core_size;
    if v < 0 { v + core_size } else { v }
}

/// Denormalise for display: values in the upper half of core are shown as
/// their negative complement, matching pmars's `denormalize` macro.
fn denormalize(value: i64, core_size: i64) -> i64 {
    if value > core_size / 2 {
        value - core_size
    } else {
        value
    }
}

/// A relative label adapter: wraps a `HashMap<String, i64>` (which holds
/// absolute label addresses) and subtracts the current line address so that
/// label references in operands evaluate to displacements.
struct RelativeSymbols<'a> {
    absolute: &'a HashMap<String, i64>,
    current_line: i64,
}

impl Symbols for RelativeSymbols<'_> {
    fn resolve(&self, name: &str) -> Option<i64> {
        self.absolute.get(name).map(|v| v - self.current_line)
    }
}

fn eval_relative(
    expr: &str,
    symbols: &HashMap<String, i64>,
    current_line: i64,
    config: Config,
) -> Result<i64, EncodeError> {
    let rel = RelativeSymbols {
        absolute: symbols,
        current_line,
    };
    let raw = evaluator::evaluate(expr, &rel).map_err(|e| EncodeError::Expression {
        expr: expr.to_string(),
        source: e,
    })?;
    Ok(denormalize(
        normalize(raw, config.core_size),
        config.core_size,
    ))
}

fn eval_absolute(
    expr: &str,
    symbols: &HashMap<String, i64>,
    config: Config,
) -> Result<i64, EncodeError> {
    let raw = evaluator::evaluate(expr, symbols).map_err(|e| EncodeError::Expression {
        expr: expr.to_string(),
        source: e,
    })?;
    Ok(normalize(raw, config.core_size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::{
        block_builder::build_blocks, expander, lexer::Lexer, normalize::NormalizedWarriorFile,
    };

    fn assemble(source: &str) -> Result<ListingOutput, Box<dyn std::error::Error>> {
        assemble_cfg(source, Config::default())
    }

    fn assemble_cfg(
        source: &str,
        config: Config,
    ) -> Result<ListingOutput, Box<dyn std::error::Error>> {
        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        let program = expander::expand(source, &blocks, &tokens, normalized.lines())?;
        Ok(encode(&program, config)?)
    }

    fn icws88_cfg() -> Config {
        Config {
            icws88: true,
            ..Config::default()
        }
    }

    fn expect_icws88_error(source: &str, needle: &str) {
        let err = assemble_cfg(source, icws88_cfg()).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(needle),
            "expected error containing {needle:?}, got {msg:?}"
        );
    }

    #[test]
    fn assertions_use_resolved_labels() {
        let source = ";ASSERT target == 1\nmov 0, 1\ntarget dat 0, 0\n";
        assert!(assemble(source).is_ok());
        let error = assemble(&source.replace("== 1", "== 0")).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<EncodeError>(),
            Some(EncodeError::AssertEvaluatedFalse(_))
        ));
    }

    #[test]
    fn max_length_counts_emitted_instructions() {
        let config = Config {
            max_length: 1,
            ..Config::default()
        };
        assert!(assemble_cfg("loop jmp loop\nend loop\n", config).is_ok());
        let error = assemble_cfg("dat 0, 0\ndat 0, 0\n", config).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<EncodeError>(),
            Some(EncodeError::TooManyInstructions { count: 2, limit: 1 })
        ));
    }

    #[test]
    fn simple_mov() {
        let out = assemble("mov 1, 2\n").unwrap();
        assert_eq!(out.instructions.len(), 1);
        let i = &out.instructions[0];
        assert_eq!(i.opcode, "MOV");
        assert_eq!(i.modifier, "I"); // both direct, default MOV mod is I
        assert_eq!(i.a_value, 1);
        assert_eq!(i.b_value, 2);
    }

    #[test]
    fn mov_with_immediate_sets_ab() {
        let out = assemble("mov #1, 2\n").unwrap();
        let i = &out.instructions[0];
        assert_eq!(i.modifier, "AB");
        assert_eq!(i.a_mode, '#');
        assert_eq!(i.b_mode, '$');
    }

    #[test]
    fn jmp_defaults_to_b() {
        let out = assemble("jmp 0, 0\n").unwrap();
        assert_eq!(out.instructions[0].modifier, "B");
    }

    #[test]
    fn forward_label_reference() {
        let out = assemble("jmp target\ntarget mov 0, 0\n").unwrap();
        let jmp = &out.instructions[0];
        assert_eq!(jmp.a_value, 1); // target is 1 instruction ahead
    }

    #[test]
    fn backward_label_reference() {
        let out = assemble("start mov 0, 0\njmp start\n").unwrap();
        let jmp = &out.instructions[1];
        assert_eq!(jmp.a_value, -1);
    }

    #[test]
    fn end_sets_org() {
        let out = assemble("start mov 0, 0\ndat 1, 1\nend start\n").unwrap();
        assert_eq!(out.org, Some(OrgTarget::Numeric(0)));
    }

    #[test]
    fn negative_value_denormalised() {
        // dat #-42, #-42 — with core_size 8000 stored as 7958; pmars prints -42.
        let out = assemble("dat #-42, #-42\n").unwrap();
        assert_eq!(out.instructions[0].a_value, -42);
        assert_eq!(out.instructions[0].b_value, -42);
    }

    #[test]
    fn complex_expression_in_operand() {
        let out = assemble("mov 1+2*3, (4-2)*5\n").unwrap();
        assert_eq!(out.instructions[0].a_value, 7);
        assert_eq!(out.instructions[0].b_value, 10);
    }

    #[test]
    fn pin_directive_populates_listing_pin() {
        let out = assemble("pin 42\nmov 0, 1\n").unwrap();
        assert_eq!(out.pin, Some(42));
    }

    #[test]
    fn pin_expression_is_not_wrapped_mod_coresize() {
        // pmars asm.c:1488 — `pSpaceIDNumber` is not an address and
        // doesn't wrap. Values outside CORESIZE must stay intact.
        let out = assemble("pin 20000\nmov 0, 1\n").unwrap();
        assert_eq!(out.pin, Some(20000));
    }

    // --- ICWS'88 validator (pmars -8) ---

    #[test]
    fn icws88_accepts_classic_dwarf() {
        // Canonical ICWS'88 dwarf: no modifiers, no '94-only modes, all
        // opcodes in the '88 core set, no banned operand-mode
        // combinations.
        let src = "\
            add #4, 3\n\
            mov 2, @2\n\
            jmp -2\n\
            dat #0, #0\n\
            end\n";
        let out = assemble_cfg(src, icws88_cfg()).unwrap();
        assert_eq!(out.instructions.len(), 4);
        // '94 defaults happen to match '88 semantics for these.
        assert_eq!(out.instructions[0].opcode, "ADD");
        assert_eq!(out.instructions[0].modifier, "AB"); // ADD #, direct → AB
        assert_eq!(out.instructions[1].modifier, "I"); // MOV direct, direct → I
    }

    #[test]
    fn icws88_identical_to_default_when_warrior_is_legal() {
        // An '88-legal warrior must produce byte-identical `ListingOutput`
        // whether the config has `icws88 = true` or `false` — the flag
        // is a parse-time tightening, not a behaviour switch.
        let src = "\
            add #4, 3\n\
            mov 2, @2\n\
            jmp -2\n\
            dat #0, #0\n\
            end\n";
        let with_flag = assemble_cfg(src, icws88_cfg()).unwrap();
        let without_flag = assemble_cfg(src, Config::default()).unwrap();
        assert_eq!(with_flag, without_flag);
    }

    #[test]
    fn icws88_rejects_94_only_opcodes() {
        for (op, needle) in [
            ("mul 1, 2", "MUL"),
            ("div 1, 2", "DIV"),
            ("mod 1, 2", "MOD"),
            ("seq 1, 2", "SEQ"),
            ("sne 1, 2", "SNE"),
            ("nop", "NOP"),
            ("ldp 0, 1", "LDP"),
            ("stp 0, 1", "STP"),
        ] {
            let src = format!("{op}\nend\n");
            expect_icws88_error(&src, needle);
        }
    }

    #[test]
    fn icws88_rejects_explicit_modifier() {
        expect_icws88_error("mov.i 1, 2\nend\n", "modifier");
    }

    #[test]
    fn icws88_rejects_94_only_addressing_modes() {
        for (src, needle) in [
            ("mov *1, 2\nend\n", "'*'"),
            ("mov 1, {2\nend\n", "'{'"),
            ("mov 1, }2\nend\n", "'}'"),
            ("mov >1, 2\nend\n", "'>'"),
        ] {
            expect_icws88_error(src, needle);
        }
    }

    #[test]
    fn icws88_dat_must_have_immediate_or_predec_operands() {
        // Both operands must be '#' or '<'.
        expect_icws88_error("dat 1, 2\nend\n", "DAT");
        expect_icws88_error("dat #1, 2\nend\n", "DAT");
        // predecrement '<' is legal.
        assemble_cfg("dat <1, <2\nend\n", icws88_cfg()).unwrap();
    }

    #[test]
    fn icws88_mov_rejects_immediate_b_operand() {
        expect_icws88_error("mov 1, #2\nend\n", "B-operand");
    }

    #[test]
    fn icws88_jmp_rejects_immediate_a_operand() {
        for op in ["jmp", "jmz", "jmn", "djn", "spl"] {
            let src = format!("{op} #1, 2\nend\n");
            expect_icws88_error(&src, "A-operand");
        }
    }

    #[test]
    fn icws88_rejects_org_directive() {
        expect_icws88_error("org start\nstart mov 1, 2\nend\n", "ORG");
    }

    #[test]
    fn icws88_rejects_pin_directive() {
        expect_icws88_error("pin 42\nmov 1, 2\nend\n", "PIN");
    }

    #[test]
    fn source_line_propagates_to_instruction() {
        let out = assemble("mov 1, 2\n; comment\nadd 3, 4\nend\n").unwrap();
        let lines: Vec<_> = out.instructions.iter().map(|i| i.source_line).collect();
        assert_eq!(lines, vec![Some(1), Some(3)]);
    }

    #[test]
    fn source_line_tracks_for_expanded_instructions() {
        // FOR body is at line 2; three unrolled copies should all
        // report line 2, then the trailing `mov 9,9` at line 4.
        let out = assemble("for 3\nmov 0, 0\nrof\nmov 9, 9\nend\n").unwrap();
        let lines: Vec<_> = out.instructions.iter().map(|i| i.source_line).collect();
        assert_eq!(lines, vec![Some(2), Some(2), Some(2), Some(4)]);
    }

    #[test]
    fn icws88_accepts_end_with_entry_point() {
        // `END start` is the '88-approved way to set the entry point,
        // and must still work under -8.
        let out = assemble_cfg("start mov 1, 2\njmp start\nend start\n", icws88_cfg()).unwrap();
        assert_eq!(out.org, Some(OrgTarget::Numeric(0)));
    }
}
