//! Normalize the input code by removing comments and whitespace.
use std::ops::Range;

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
    /// When does the line start (trimmed of whitespace+comments).
    pub sem_start: u16,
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
}

impl std::fmt::Display for PLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.kind)?;

        if self.sem_start < self.sem_end {
            write!(f, " [{}..{}]", self.sem_start, self.sem_end)?;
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

        while i < self.buf.len() {
            let token = &self.buf.tokens[i];
            if token.kind == PTokenKind::Newline {
                if line_start < i {
                    let line = self.build_line(&self.buf.tokens[line_start..i], line_start..i);
                    let is_for_directive = line.kind == LineKind::DirectiveFor;
                    self.lines.push(line);

                    if is_for_directive {
                        // The line after a FOR directive is the RawString body, which we skip.
                        // First, advance past the FOR line's newline.
                        i += 1;
                        line_start = i;

                        // Now, find the newline of the RawString line.
                        while i < self.buf.len() && self.buf.tokens[i].kind != PTokenKind::Newline {
                            i += 1;
                        }
                        // We are now at the newline of the RawString line.
                        // The loop will naturally advance past it.
                        line_start = i + 1;
                    }
                } else {
                    self.lines.push(self.build_empty_line(i));
                }
                i += 1;
                line_start = i;
                continue;
            }

            i += 1;
        }

        if line_start < self.buf.len() {
            self.lines
                .push(self.build_line(&self.buf.tokens[line_start..], line_start..self.buf.len()));
        }

        self.lines.shrink_to_fit();

        Ok(())
    }

    fn build_line(&self, tokens: &[PToken], range: Range<usize>) -> PLine {
        let mut first_comment_rel: Option<u16> = None;
        let mut equ_count = 0_u16;
        let mut for_count = 0_u16;
        let mut rof_count = 0_u16;
        let mut opcode_count = 0_u16;

        let mut sem_start = 0usize;
        let mut sem_end = range.end - range.start;

        for (i_rel, t) in tokens.iter().enumerate() {
            let k = t.kind;
            if is_comment(k) && first_comment_rel.is_none() {
                first_comment_rel = Some(i_rel as u16);
                sem_end = i_rel;
                break;
            }
        }

        // Skip leading whitespace
        while sem_start < sem_end && is_whitespace(tokens[sem_start].kind) {
            sem_start += 1;
        }

        // Skip trailing whitespace
        while sem_end > sem_start && is_whitespace(tokens[sem_end - 1].kind) {
            sem_end -= 1;
        }

        let sem_empty = sem_start >= sem_end;

        let span = if !sem_empty {
            let first = &tokens[sem_start];
            let mut s = first.span;
            for t in &tokens[sem_start..sem_end] {
                s = s.union(&t.span);
            }
            s
        } else if !tokens.is_empty() {
            let t = &tokens[0];
            Span {
                start: t.span.start,
                length: 0,
            }
        } else {
            Span {
                start: 0,
                length: 0,
            }
        };

        let mut line_kind = LineKind::Empty;
        let mut first_opcode_rel: Option<u16> = None;
        let mut starts_with_label = false;

        if !sem_empty {
            for (i_rel, t) in tokens[sem_start..sem_end].iter().enumerate() {
                match t.kind {
                    PTokenKind::Equ => equ_count += 1,
                    PTokenKind::For => for_count += 1,
                    PTokenKind::Rof => rof_count += 1,
                    PTokenKind::Opcode => {
                        opcode_count += 1;
                        if first_opcode_rel.is_none() {
                            first_opcode_rel = Some((sem_start + i_rel) as u16)
                        }
                    }
                    _ => {}
                }
            }

            let (line_starts_with_label, kind) = first_non_label(tokens, 0..tokens.len());
            starts_with_label = line_starts_with_label;
            line_kind = match kind {
                Some(PTokenKind::For) => LineKind::DirectiveFor,
                Some(PTokenKind::Rof) => LineKind::DirectiveRof,
                Some(PTokenKind::Equ) => LineKind::DirectiveEqu,
                _ => LineKind::CodeLike,
            }
        }

        PLine {
            range,
            span,
            kind: line_kind,
            sem_start: sem_start as u16,
            sem_end: sem_end as u16,
            first_comment_rel,
            first_opcode_rel,
            starts_with_label,
            equ_count,
            for_count,
            rof_count,
            opcode_count,
        }
    }

    fn build_empty_line(&self, start: usize) -> PLine {
        let span = self.buf.tokens[start]
            .span
            .union(&self.buf.tokens[start].span);
        PLine {
            range: start..start + 1,
            span,
            kind: LineKind::Empty,
            sem_start: 0,
            sem_end: 0,
            first_comment_rel: None,
            first_opcode_rel: None,
            starts_with_label: false,
            equ_count: 0,
            for_count: 0,
            rof_count: 0,
            opcode_count: 0,
        }
    }
}

#[inline]
fn is_whitespace(k: PTokenKind) -> bool {
    matches!(k, PTokenKind::Whitespace)
}

#[inline]
fn is_comment(k: PTokenKind) -> bool {
    matches!(k, PTokenKind::Comment)
}

fn first_non_label(tokens: &[PToken], range: Range<usize>) -> (bool, Option<PTokenKind>) {
    let mut line_starts_with_labels = false;
    let mut first_none_label = None;
    for t in &tokens[range] {
        if matches!(t.kind, PTokenKind::Ident | PTokenKind::Comma) {
            line_starts_with_labels = true;
        } else if !matches!(t.kind, PTokenKind::Whitespace | PTokenKind::RawString) {
            // Skip whitespace, find first significant token
            first_none_label = Some(t.kind);
            break;
        }
    }
    (line_starts_with_labels, first_none_label)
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
        assert_eq!(lines[0].sem_start, 0);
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
        assert_eq!(lines[0].sem_start, 1); // Skips leading whitespace token
        assert!(lines[0].sem_end > lines[0].sem_start);

        // Trailing whitespace
        let result = normalize_input("mov 1, 2  \t\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert_eq!(lines[0].sem_start, 0);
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
        let result = normalize_input("mov 1, 2 ; comment\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].first_comment_rel.is_some());
        assert!(lines[0].opcode_count > 0);
        assert_eq!(lines[0].span.start, 0);
        assert_eq!(lines[0].span.length, 8);

        // Double comment for some reason
        let result = normalize_input("mov 1, 2 ;comment1 ; comment 2\n");
        let lines = result.lines();
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0].kind, LineKind::CodeLike));
        assert!(lines[0].first_comment_rel.is_some());
        assert!(lines[0].opcode_count > 0);
        assert_eq!(lines[0].span.start, 0);
        assert_eq!(lines[0].span.length, 8);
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

        // sem_start should skip leading whitespace
        assert_eq!(line.sem_start, 1);

        // sem_end should stop at comment
        assert!(line.sem_end < line.first_comment_rel.unwrap());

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

        assert_eq!(lines.len(), 5);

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
    }

    // Snapshot tests for warrior files
    macro_rules! snapshot_warrior {
        ($name:ident) => {
            mod $name {
                use super::*;

                #[test]
                fn normalize_snapshot() {
                    let normalized = normalize_warrior(stringify!($name));
                    let lines: Vec<String> = normalized
                        .lines()
                        .iter()
                        .map(|line| format!("{}", line))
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
}
