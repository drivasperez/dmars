use std::collections::HashMap;

use crate::asm::types::Span;

pub mod lexer;
pub mod symbol_table;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Block<'s> {
    Code(&'s str, Span),
    Equ {
        name: &'s str,
        value: &'s str,
        span: Span,
    },
    For {
        counter: &'s str,
        count_expr: &'s str,
        body: Vec<Block<'s>>,
        span: Span,
    },
}

struct ExpandedLine {
    text: String,
    span: Span,
    pending_labels: Vec<String>,
}

struct PreprocessedCode {
    lines: Vec<ExpandedLine>,
    labels: HashMap<String, u32>,
}
