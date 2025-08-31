#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub length: u32,
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.start(), self.end())
    }
}

impl Span {
    pub fn new(start: usize, length: usize) -> Self {
        Span {
            start: start as u32,
            length: length as u32,
        }
    }

    pub fn start(&self) -> usize {
        self.start as usize
    }

    pub fn length(&self) -> usize {
        self.length as usize
    }

    pub fn end(&self) -> usize {
        (self.start + self.length) as usize
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        self.start()..self.end()
    }

    /// Returns the line and column information of the beginning of the span.
    pub fn beginning(&self, source: &str) -> LineInfo {
        let mut line = 1;
        let mut column = 1;
        for i in 0..self.start {
            if source.as_bytes()[i as usize] == b'\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        LineInfo { line, column }
    }

    pub fn union(&self, other: &Span) -> Span {
        let start = self.start().min(other.start());
        let end = self.end().max(other.end());
        Span::new(start, end - start)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LineInfo {
    line: u32,
    column: u32,
}

impl LineInfo {
    pub fn line(&self) -> u32 {
        self.line
    }

    pub fn column(&self) -> u32 {
        self.column
    }
}
