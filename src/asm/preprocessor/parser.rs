use crate::asm::{preprocessor::lexer::PToken, types::Span};

pub enum Block {
    Code {
        line_idx: usize,
    },
    Equ {
        name: String,
        body: Vec<PToken>,
        span: Span,
    },
    For {
        counter: String,
        count_expr: Vec<PToken>,
        body: Vec<Block>,
        span: Span,
    },
}
