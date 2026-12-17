//! Parser for pmars's `-A` assembler listing output, producing the
//! same [`ListingOutput`] shape that [`dmars::asm::assemble`] returns.
//! This is the bridge between pmars's textual output and a structured
//! representation we can diff.
//!
//! Design points:
//!
//! * **Permissive.** pmars emits a mix of listing lines, warning/error
//!   blocks, and plain-text chatter ("Number of warnings: 1", …).
//!   Unknown lines are dropped silently. The parser's job is to
//!   extract the load-file — not to be a full pmars-output parser.
//!
//! * **Two-line warning/error blocks.** pmars prints
//!   `"Warning in line N"` followed by an indented message; we stitch
//!   them back together.
//!
//! * **No source-line info.** pmars's `-A` format carries the final
//!   load-file only — no mapping back to source. `Instruction`s we
//!   construct here always have `source_line = None`.
//!
//! The parser is pure Rust and has no dependency on the pmars C code,
//! so it lives outside the `oracle-pmars` feature gate. This lets
//! tests and external users parse saved listing output without
//! pulling in a C toolchain.

use crate::asm::listing::{Instruction, ListingOutput, OrgTarget};

/// Parse a pmars `-A` listing into a [`ListingOutput`]. See the module
/// docs for what shapes are recognised and what is intentionally
/// dropped.
pub fn parse_listing(output: &str) -> ListingOutput {
    let mut parsed = ListingOutput::default();
    let mut collecting_error: Option<String> = None;

    for raw_line in output.lines() {
        if let Some(rest) = raw_line.strip_prefix("Warning in line ") {
            collecting_error = Some(format!("Warning in line {rest}"));
            continue;
        }
        if let Some(rest) = raw_line.strip_prefix("Error in line ") {
            collecting_error = Some(format!("Error in line {rest}"));
            continue;
        }
        if let Some(collected) = collecting_error.take() {
            if raw_line.trim_start().starts_with('\'') || raw_line.starts_with("        ") {
                let combined = format!("{collected}\n{raw_line}");
                if combined.contains("Warning") {
                    parsed.warnings.push(combined);
                } else {
                    parsed.errors.push(combined);
                }
                continue;
            } else {
                if collected.starts_with("Warning") {
                    parsed.warnings.push(collected);
                } else {
                    parsed.errors.push(collected);
                }
            }
        }

        if let Some(rest) = raw_line.strip_prefix("Program \"") {
            if let Some((name, rest)) = rest.split_once("\" (length ") {
                parsed.name = Some(name.to_string());
                if let Some((len_s, rest)) = rest.split_once(") by \"") {
                    parsed.length = len_s.parse().ok();
                    if let Some(author) = rest.strip_suffix('\"') {
                        parsed.author = Some(author.to_string());
                    }
                }
            }
            continue;
        }

        let trimmed = raw_line.trim_end();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(target) = parse_org_line(trimmed) {
            parsed.org = Some(target);
            continue;
        }

        if let Some(inst) = parse_instruction_line(trimmed) {
            parsed.instructions.push(inst);
            continue;
        }
    }

    if let Some(pending) = collecting_error {
        if pending.starts_with("Warning") {
            parsed.warnings.push(pending);
        } else {
            parsed.errors.push(pending);
        }
    }

    parsed
}

fn parse_org_line(line: &str) -> Option<OrgTarget> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("ORG")?;
    let value = rest.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(n) = value.parse::<i64>() {
        Some(OrgTarget::Numeric(n))
    } else {
        Some(OrgTarget::Symbolic(value.to_string()))
    }
}

fn parse_instruction_line(line: &str) -> Option<Instruction> {
    // pmars format (from disasm.c): "%-6s %3s%c%-2s %c%6d, %c%6d %4s"
    //    label(6) ' ' opcode(3) '.' mod(2) ' ' amode avalue(6) ',' ' ' bmode bvalue(6) ' '(4)
    if line.len() < 7 {
        return None;
    }

    let label_field = &line[..6];
    let after_label = &line[6..];
    let label = {
        let trimmed = label_field.trim();
        if trimmed.is_empty() {
            None
        } else if trimmed.chars().next()?.is_ascii_alphabetic() {
            Some(trimmed.to_string())
        } else {
            return None;
        }
    };

    let rest = after_label.trim_start();
    let opcode_end = rest
        .char_indices()
        .find(|(_, c)| !c.is_ascii_alphabetic())
        .map(|(i, _)| i)?;
    let opcode = rest[..opcode_end].trim().to_string();
    if opcode.is_empty() || !opcode.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let sep = rest.as_bytes().get(opcode_end).copied();
    let after_opcode = &rest[opcode_end + 1..];
    let (modifier, after_mod) = if sep == Some(b'.') {
        let mut mod_end = 0;
        for (i, c) in after_opcode.char_indices() {
            if c.is_ascii_alphabetic() {
                mod_end = i + c.len_utf8();
            } else {
                break;
            }
        }
        if mod_end == 0 {
            return None;
        }
        (
            after_opcode[..mod_end].to_string(),
            after_opcode[mod_end..].trim_start(),
        )
    } else {
        (String::new(), after_opcode.trim_start())
    };

    let (a_mode, a_rest) = split_mode_symbol(after_mod)?;
    let (a_value_str, after_a) = a_rest
        .trim_start()
        .split_once(',')
        .map(|(v, r)| (v.trim(), r.trim_start()))?;
    let a_value: i64 = a_value_str.parse().ok()?;

    let (b_mode, b_rest) = split_mode_symbol(after_a)?;
    let b_value: i64 = b_rest.split_whitespace().next()?.parse().ok()?;

    Some(Instruction {
        label,
        opcode,
        modifier,
        a_mode,
        a_value,
        b_mode,
        b_value,
        source_line: None,
    })
}

fn split_mode_symbol(s: &str) -> Option<(char, &str)> {
    let s = s.trim_start();
    let ch = s.chars().next()?;
    if matches!(ch, '#' | '$' | '@' | '<' | '>' | '*' | '{' | '}') {
        Some((ch, &s[ch.len_utf8()..]))
    } else {
        None
    }
}
