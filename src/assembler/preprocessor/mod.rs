use crate::assembler::types::LineInfo;

pub mod symbol_table;

struct Span {
    start: u32,
    length: u32,
}

impl Span {
    pub fn new(start: u32, length: u32) -> Self {
        Span { start, length }
    }

    pub fn end(&self) -> u32 {
        self.start + self.length
    }

    pub fn line_info(&self, source: &str) -> LineInfo {
        let mut line = 1;
        let mut column = 1;
        let mut index = self.start as usize;

        while index > 0 && source.chars().nth(index - 1) != Some('\n') {
            if source.chars().nth(index - 1) == Some('\t') {
                column += 4;
            } else {
                column += 1;
            }
            index -= 1;
        }

        LineInfo { line, column }
    }
}
