//! Normalize the input code by removing comments and whitespace.
use std::ops::Range;

// TODO: This module allocates a lot of vecs in places where it is not strictly necessary.

use crate::asm::{
    preprocessor::{
        error::PreprocessorResult,
        lexer::{PToken, PTokenKind},
    },
    types::Span,
};

pub struct TokenBuf {
    pub tokens: Vec<PToken>,
}

#[derive(Default)]
struct TokenCounts {
    equ: u16,
    for_count: u16,
    rof: u16,
    opcode: u16,
}

impl TokenBuf {
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}

pub struct PLine {
    /// Token range in buffer
    pub range: std::ops::Range<usize>,
    /// Source code span of underlying tokens
    pub span: Span,
    pub kind: LineKind,
    /// When does the line end (trimmed of whitespace+comments).
    pub sem_end: u16,

    // Positions of first comment and opcode tokens (relative to line start)
    pub first_comment_rel: Option<u16>,
    pub first_opcode_rel: Option<u16>,
    // Does the line start with 1+ labels?
    pub starts_with_label: bool,

    // Counters for opcode and pseudo-opcodes. There should only be one of each.
    pub opcode_count: u16,
    pub equ_count: u16,
    pub for_count: u16,
    pub rof_count: u16,

    /// Span of the line-ending newline token (\n = length 1, \r\n = length 2)
    pub line_break: Option<Span>,
}

impl PLine {
    /// Display the line with line/column information from source text
    pub fn display_with_location(&self, source: &str) -> String {
        let line_info = self.span.beginning(source);
        let mut result = format!("{} @{}:{}", self.kind, line_info.line(), line_info.column());

        if self.sem_end > 0 {
            result.push_str(&format!(" [0..{}]", self.sem_end));
        } else {
            result.push_str(" [empty]");
        }

        let mut parts = Vec::new();
        if self.starts_with_label {
            parts.push("labels".to_string());
        }
        if let Some(pos) = self.first_comment_rel {
            parts.push(format!("comment@{}", pos));
        }
        if let Some(pos) = self.first_opcode_rel {
            parts.push(format!("opcode@{}", pos));
        }
        if self.opcode_count > 0 {
            parts.push(format!("op:{}", self.opcode_count));
        }
        if self.equ_count > 0 {
            parts.push(format!("equ:{}", self.equ_count));
        }
        if self.for_count > 0 {
            parts.push(format!("for:{}", self.for_count));
        }
        if self.rof_count > 0 {
            parts.push(format!("rof:{}", self.rof_count));
        }

        if !parts.is_empty() {
            result.push_str(&format!(" ({})", parts.join(", ")));
        }

        result
    }
}

impl std::fmt::Display for PLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.kind)?;

        if self.sem_end > 0 {
            write!(f, " [0..{}]", self.sem_end)?;
        } else {
            write!(f, " [empty]")?;
        }

        let mut parts = Vec::new();
        if self.starts_with_label {
            parts.push("labels".to_string());
        }
        if let Some(pos) = self.first_comment_rel {
            parts.push(format!("comment@{}", pos));
        }
        if let Some(pos) = self.first_opcode_rel {
            parts.push(format!("opcode@{}", pos));
        }
        if self.opcode_count > 0 {
            parts.push(format!("op:{}", self.opcode_count));
        }
        if self.equ_count > 0 {
            parts.push(format!("equ:{}", self.equ_count));
        }
        if self.for_count > 0 {
            parts.push(format!("for:{}", self.for_count));
        }
        if self.rof_count > 0 {
            parts.push(format!("rof:{}", self.rof_count));
        }

        if !parts.is_empty() {
            write!(f, " ({})", parts.join(", "))?;
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    /// Only Whitespace/Comments
    Empty,
    /// x, y EQU rawstring
    DirectiveEqu,
    /// Starts with for
    DirectiveFor,
    /// Starts with rof
    DirectiveRof,
    /// Miscellaneous code (may have leading labels)
    CodeLike,
}

impl std::fmt::Display for LineKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LineKind::Empty => write!(f, "Empty"),
            LineKind::DirectiveEqu => write!(f, "EQU"),
            LineKind::DirectiveFor => write!(f, "FOR"),
            LineKind::DirectiveRof => write!(f, "ROF"),
            LineKind::CodeLike => write!(f, "Code"),
        }
    }
}

pub struct NormalizedWarriorFile {
    buf: TokenBuf,
    lines: Vec<PLine>,
}

impl NormalizedWarriorFile {
    fn new(tokens: Vec<PToken>) -> Self {
        Self {
            buf: TokenBuf { tokens },
            lines: Vec::new(),
        }
    }

    pub fn from_tokens(tokens: Vec<PToken>) -> PreprocessorResult<Self> {
        let mut file = Self::new(tokens);
        file.normalize()?;
        Ok(file)
    }

    pub fn lines(&self) -> &[PLine] {
        &self.lines
    }

    pub fn tokens(&self) -> &[PToken] {
        &self.buf.tokens
    }

    fn normalize(&mut self) -> PreprocessorResult<()> {
        let mut i = 0;
        let mut line_start = 0;
        let mut last_was_for = false;

        while i < self.buf.len() {
            let token = &self.buf.tokens[i];
            if token.kind == PTokenKind::Newline {
                let newline_span = token.span;
                if line_start < i {
                    let line_tokens = &self.buf.tokens[line_start..i];

                    // Check if this line is a standalone RawString (FOR/ROF body content)
                    let is_standalone_rawstring =
                        self.is_standalone_for_rof_rawstring(line_tokens, last_was_for);

                    if !is_standalone_rawstring {
                        let mut line = self.build_line(line_tokens, line_start..i);
                        line.line_break = Some(newline_span);
                        // Track if this line contains a FOR token
                        last_was_for = line_tokens.iter().any(|t| t.kind == PTokenKind::For);
                        self.lines.push(line);
                    }
                } else {
                    let mut empty_line = self.build_empty_line(i);
                    empty_line.line_break = Some(newline_span);
                    self.lines.push(empty_line);
                    last_was_for = false;
                }
                i += 1;
                line_start = i;
                continue;
            }

            i += 1;
        }

        if line_start < self.buf.len() {
            let line_tokens = &self.buf.tokens[line_start..];
            let is_standalone_rawstring =
                self.is_standalone_for_rof_rawstring(line_tokens, last_was_for);

            if !is_standalone_rawstring {
                // Final line without newline terminator
                let line = self.build_line(line_tokens, line_start..self.buf.len());
                // line_break remains None for final line without terminating newline
                self.lines.push(line);
            }
        }

        self.lines.shrink_to_fit();

        Ok(())
    }

    fn build_line(&self, tokens: &[PToken], range: Range<usize>) -> PLine {
        // Phase 1: Calculate semantic bounds
        let (sem_end, first_comment_rel) = self.calculate_semantic_bounds(tokens);

        // Phase 2: Analyze semantic content
        let semantic_tokens = &tokens[..sem_end];
        let (starts_with_label, first_non_label_idx) = self.analyze_labels(semantic_tokens);
        let token_counts = self.count_tokens(semantic_tokens);

        // Phase 3: Classify line type
        let line_kind = if semantic_tokens.is_empty() {
            LineKind::Empty
        } else {
            self.classify_line_type(semantic_tokens, first_non_label_idx)
        };

        // Calculate span
        let span = self.calculate_span(tokens, sem_end);

        // Find first opcode position (relative to line start)
        let first_opcode_rel = self.find_first_opcode_position(tokens, sem_end);

        PLine {
            range,
            span,
            kind: line_kind,
            sem_end: sem_end as u16,
            first_comment_rel,
            first_opcode_rel,
            starts_with_label,
            equ_count: token_counts.equ,
            for_count: token_counts.for_count,
            rof_count: token_counts.rof,
            opcode_count: token_counts.opcode,
            line_break: None, // Will be populated in the next step
        }
    }

    fn calculate_semantic_bounds(&self, tokens: &[PToken]) -> (usize, Option<u16>) {
        // Find first comment (terminates semantic content)
        let mut first_comment_rel = None;
        let mut sem_end = tokens.len();

        for (i, token) in tokens.iter().enumerate() {
            if is_comment(token.kind) {
                first_comment_rel = Some(i as u16);
                sem_end = i;
                break;
            }
        }

        (sem_end, first_comment_rel)
    }

    fn analyze_labels(&self, semantic_tokens: &[PToken]) -> (bool, usize) {
        // Use the same logic as the original first_non_label function
        // Skip whitespace and RawString like the original did
        let mut has_labels = false;
        let mut first_non_label_idx = None;

        for (i, token) in semantic_tokens.iter().enumerate() {
            if matches!(token.kind, PTokenKind::Ident | PTokenKind::Comma) {
                has_labels = true;
            } else if !matches!(token.kind, PTokenKind::RawString) {
                // Found first significant non-label token (skip rawstring like original)
                first_non_label_idx = Some(i);
                break;
            }
        }

        (
            has_labels,
            first_non_label_idx.unwrap_or(semantic_tokens.len()),
        )
    }

    fn count_tokens(&self, semantic_tokens: &[PToken]) -> TokenCounts {
        let mut counts = TokenCounts::default();

        for token in semantic_tokens {
            match token.kind {
                PTokenKind::Equ => counts.equ += 1,
                PTokenKind::For => counts.for_count += 1,
                PTokenKind::Rof => counts.rof += 1,
                PTokenKind::Opcode => counts.opcode += 1,
                _ => {}
            }
        }

        counts
    }

    fn classify_line_type(
        &self,
        semantic_tokens: &[PToken],
        first_non_label_idx: usize,
    ) -> LineKind {
        // Look at the first significant token after labels
        for token in &semantic_tokens[first_non_label_idx..] {
            match token.kind {
                PTokenKind::For => return LineKind::DirectiveFor,
                PTokenKind::Rof => return LineKind::DirectiveRof,
                PTokenKind::Equ => return LineKind::DirectiveEqu,
                _ => return LineKind::CodeLike,
            }
        }

        LineKind::CodeLike
    }

    fn calculate_span(&self, tokens: &[PToken], sem_end: usize) -> Span {
        if sem_end > 0 {
            let first = &tokens[0];
            let mut span = first.span;
            for token in &tokens[..sem_end] {
                span = span.union(&token.span);
            }
            span
        } else if !tokens.is_empty() {
            let token = &tokens[0];
            Span {
                start: token.span.start,
                length: 0,
            }
        } else {
            Span {
                start: 0,
                length: 0,
            }
        }
    }

    fn find_first_opcode_position(&self, tokens: &[PToken], sem_end: usize) -> Option<u16> {
        for (i, token) in tokens[..sem_end].iter().enumerate() {
            if token.kind == PTokenKind::Opcode {
                return Some((i) as u16);
            }
        }
        None
    }

    /// Check if a line consists only of a standalone RawString token (FOR/ROF body content)
    /// that should be omitted from normalize output
    fn is_standalone_for_rof_rawstring(&self, tokens: &[PToken], last_was_for: bool) -> bool {
        // Skip whitespace and comments to find semantic tokens
        let semantic_tokens: Vec<&PToken> = tokens
            .iter()
            .filter(|t| !matches!(t.kind, PTokenKind::Comment))
            .collect();

        // If there's exactly one semantic token and it's a RawString, it might be FOR/ROF body
        if semantic_tokens.len() == 1 && semantic_tokens[0].kind == PTokenKind::RawString {
            // Additional heuristic: if the previous line was a FOR, this RawString is likely the body
            return last_was_for;
        }

        false
    }

    fn build_empty_line(&self, start: usize) -> PLine {
        let span = self.buf.tokens[start]
            .span
            .union(&self.buf.tokens[start].span);

        PLine {
            range: start..start + 1,
            span,
            kind: LineKind::Empty,
            sem_end: 0,
            first_comment_rel: None,
            first_opcode_rel: None,
            starts_with_label: false,
            equ_count: 0,
            for_count: 0,
            rof_count: 0,
            opcode_count: 0,
            line_break: None, // Will be set by caller
        }
    }
}

#[inline]
fn is_comment(k: PTokenKind) -> bool {
    matches!(k, PTokenKind::Comment)
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::asm::preprocessor::lexer::Lexer;

    fn load_warrior(name: &str) -> String {
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");
        let warrior_path = warriors_dir.join(format!("{}.red", name));
        std::fs::read_to_string(warrior_path).unwrap()
    }

    fn tokenize_input(input: &str) -> Vec<PToken> {
        let mut lexer = Lexer::new(input);
        lexer.lex_to_end().unwrap();
        lexer.tokens()
    }

    fn normalize_input(input: &str) -> NormalizedWarriorFile {
        let tokens = tokenize_input(input);

        NormalizedWarriorFile::from_tokens(dbg!(tokens)).unwrap()
    }

    fn normalize_warrior(name: &str) -> NormalizedWarriorFile {
        let content = load_warrior(name);
        normalize_input(&content)
    }

    #[test]
    fn test_empty_lines() {
        // Truly empty line (just newline)
        let result = normalize_input("\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::Empty));
        assert_eq!(lines[0].sem_end, 0);

        // Only whitespace
        let result = normalize_input("  \t  \n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::Empty));

        // Only comments
        let result = normalize_input("; this is just a comment\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::Empty));
        assert!(lines[0].first_comment_rel.is_some());
    }

    #[test]
    fn test_whitespace_handling() {
        // Leading whitespace
        let result = normalize_input("  mov 1, 2\n");
        let lines = result.lines();

        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].sem_end > 0);

        // Trailing whitespace
        let result = normalize_input("mov 1, 2  \t\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        // sem_end should exclude trailing whitespace
        assert!(lines[0].sem_end < 9); // Less than position of trailing spaces
    }

    #[test]
    fn test_comment_placement() {
        // Comment at start
        let result = normalize_input("; comment only\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::Empty));
        assert_eq!(lines[0].first_comment_rel, Some(0));

        // Comment at end
        let source = "mov 1, 2 ; comment\n";
        let result = normalize_input(source);
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].first_comment_rel.is_some());
        assert!(lines[0].opcode_count > 0);
        insta::assert_snapshot!(source[lines[0].span.range()], @"mov 1, 2");

        // Double comment for some reason
        let source = "mov 1, 2 ;comment1 ; comment 2\n";
        let result = normalize_input(source);
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].first_comment_rel.is_some());
        assert!(lines[0].opcode_count > 0);
        insta::assert_snapshot!(source[lines[0].span.range()], @"mov 1, 2");
    }

    #[test]
    fn test_label_detection() {
        // Single label
        let result = normalize_input("label mov 1, 2\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].starts_with_label);
        assert!(lines[0].opcode_count > 0);

        // Multiple labels
        let result = normalize_input("label1, label2 mov 1, 2\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].starts_with_label);

        // Label with EQU
        let result = normalize_input("label equ 42\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::DirectiveEqu));
        assert!(lines[0].starts_with_label);
        assert_eq!(lines[0].equ_count, 1);
    }

    #[test]
    fn test_directive_classification() {
        // EQU directive
        let result = normalize_input("CONSTANT equ 42\n");
        let lines = result.lines();

        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::DirectiveEqu));
        assert_eq!(lines[0].equ_count, 1);

        // FOR directive
        let result = normalize_input("for i < 10\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::DirectiveFor));
        assert_eq!(lines[0].for_count, 1);

        // ROF directive
        let result = normalize_input("rof\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::DirectiveRof));
        assert_eq!(lines[0].rof_count, 1);
    }

    #[test]
    fn test_mixed_content_counting() {
        // Multiple opcodes on one line (should be unusual but handled)
        let result = normalize_input("mov add sub\n");
        let lines = result.lines();

        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert_eq!(lines[0].opcode_count, 3);

        // Test that mixed keywords are counted correctly
        let result = normalize_input("opcode_keyword equ another_equ_keyword\n");
        let lines = result.lines();

        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::DirectiveEqu));
        assert_eq!(lines[0].equ_count, 1);
    }

    #[test]
    fn test_boundary_conditions() {
        // Single token line
        let result = normalize_input("mov\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert_eq!(lines[0].opcode_count, 1);

        // No newline at end
        let result = normalize_input("mov 1, 2");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
    }

    #[test]
    fn test_semantic_bounds() {
        // Verify sem_start and sem_end are correct
        let result = normalize_input("  label  mov  1,  2  ; comment\n");
        let lines = result.lines();

        assert_eq!(lines.len(), 1);
        let line = &lines[0];

        // sem_end should stop at comment (not include it)
        dbg!(line.sem_end);
        dbg!(line.first_comment_rel.unwrap());
        assert_eq!(line.sem_end, line.first_comment_rel.unwrap());

        // Should detect both label and opcode
        assert!(line.starts_with_label);
        assert!(line.opcode_count > 0);
        assert!(line.first_opcode_rel.is_some());
    }

    #[test]
    fn test_multiple_lines() {
        let input = "line1 mov 1, 2\n; comment line\nlabel2 equ 42\n\nfor i\nrof\n";
        let result = normalize_input(input);
        let lines = result.lines();

        assert_eq!(lines.len(), 6); // Now 6 lines - RawString body is omitted

        // Line 1: labeled code
        assert_eq!(lines[0].kind, LineKind::CodeLike);
        assert!(lines[0].starts_with_label);

        // Line 2: comment only
        assert_eq!(lines[1].kind, LineKind::Empty);
        assert!(lines[1].first_comment_rel.is_some());

        // Line 3: EQU
        assert_eq!(lines[2].kind, LineKind::DirectiveEqu);
        assert!(lines[2].starts_with_label);

        // Line 4: empty
        assert_eq!(lines[3].kind, LineKind::Empty);

        // Line 5: FOR
        assert_eq!(lines[4].kind, LineKind::DirectiveFor);

        // Line 6: ROF (RawString body was omitted)
        assert_eq!(lines[5].kind, LineKind::DirectiveRof);
    }

    #[test]
    fn test_display_with_location() {
        let input = "line1 mov 1, 2\n; comment line\nlabel2 equ 42\n\nfor i\nrof\n";
        let result = normalize_input(input);
        let lines = result.lines();

        // Test line/column information
        let line0_with_location = lines[0].display_with_location(input);
        let line2_with_location = lines[2].display_with_location(input);
        let line4_with_location = lines[4].display_with_location(input);
        let line5_with_location = lines[5].display_with_location(input);

        println!("Line 0: {}", line0_with_location);
        println!("Line 2: {}", line2_with_location);
        println!("Line 4: {}", line4_with_location);
        println!("Line 5: {}", line5_with_location);

        assert!(line0_with_location.contains("@1:1")); // First line, first column
        assert!(line2_with_location.contains("@3:1")); // Third line, first column
        assert!(line4_with_location.contains("@5:1")); // Fifth line, first column (FOR)
        assert!(line5_with_location.contains("@6:1")); // Sixth line, first column (ROF)

        // Test that all the original display information is still there
        assert!(line0_with_location.contains("Code"));
        assert!(line0_with_location.contains("labels"));
        assert!(line2_with_location.contains("EQU"));
        assert!(line4_with_location.contains("FOR"));
        assert!(line5_with_location.contains("ROF"));
    }

    // Snapshot tests for warrior files
    macro_rules! snapshot_warrior {
        ($name:ident) => {
            mod $name {
                use super::*;

                #[test]
                fn normalize_snapshot() {
                    let content = load_warrior(stringify!($name));
                    let normalized = normalize_input(&content);
                    let lines: Vec<String> = normalized
                        .lines()
                        .iter()
                        .map(|line| line.display_with_location(&content))
                        .collect();
                    insta::assert_debug_snapshot!(lines);
                }
            }
        };
    }

    snapshot_warrior!(aeka);
    snapshot_warrior!(flashpaper);
    snapshot_warrior!(pspace);
    snapshot_warrior!(rave);
    snapshot_warrior!(test_eval);
    snapshot_warrior!(validate);

    // ==========================================================================
    // FOR/ROF Edge Case Tests - Documenting ROF classification behavior
    // ==========================================================================

    #[test]
    fn test_rof_classification_valid_cases() {
        // Test that normalizer correctly classifies ROF lines

        // Valid ROF - just "rof" on its own line
        let result = normalize_input("rof\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, LineKind::DirectiveRof);
        assert_eq!(lines[0].rof_count, 1);

        // Valid ROF with trailing comment
        let result = normalize_input("rof ; comment\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, LineKind::DirectiveRof);
        assert_eq!(lines[0].rof_count, 1);

        // Valid ROF with leading whitespace
        let result = normalize_input("  rof\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, LineKind::DirectiveRof);
    }

    #[test]
    fn test_rof_with_trailing_condition_classification() {
        // ROF with trailing conditional (pMARS feature used in pspace.red)
        // "rof CONDITION" is valid per grammar: "rof" this_string "\n"
        // Note: This tests standalone ROF classification, not inside FOR body
        let result = normalize_input("rof WARRIORS <= 2\n");
        let lines = result.lines();

        // Should still be classified as DirectiveRof
        // The trailing text is just captured as part of the ROF line
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, LineKind::DirectiveRof);
    }
}
