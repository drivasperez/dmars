//! Label resolution phase: Collect labels and resolve expressions.
//!
//! This module takes `Vec<ExpandedLine>` and produces `Vec<ResolvedInstruction>` by:
//! 1. Collecting all labels and assigning addresses (pass 1)
//! 2. Evaluating all expressions with the complete symbol table (pass 2)

use crate::asm::{
    preprocessor::{
        error::{PreprocessorError, PreprocessorResult},
        expander::{DirectiveKind, ExpandedLine, LineContent},
        lexer::{PToken, PTokenKind},
        symbol_table::{SymbolTable, SymbolValue},
    },
    types::Span,
};

/// A fully resolved instruction ready for encoding.
#[derive(Debug, Clone)]
pub struct ResolvedInstruction {
    /// The opcode (e.g., "MOV", "ADD", "DAT")
    pub opcode: String,
    /// Optional modifier (e.g., "AB", "BA", "F")
    pub modifier: Option<String>,
    /// A-field addressing mode and value
    pub a_mode: AddressMode,
    pub a_value: i64,
    /// B-field addressing mode and value
    pub b_mode: AddressMode,
    pub b_value: i64,
    /// Source span for error reporting
    pub span: Span,
}

/// Addressing modes in Redcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressMode {
    #[default]
    Direct,      // (no prefix)
    Immediate,   // #
    Indirect,    // @
    PreDecrement, // <
    PostIncrement, // >
    AIndirect,   // *
    APreDecrement, // {
    APostIncrement, // }
}

impl AddressMode {
    /// Parse an address mode from a token.
    pub fn from_token(token: &PToken, source: &str) -> Option<Self> {
        match token.kind {
            PTokenKind::Hash => Some(AddressMode::Immediate),
            PTokenKind::At => Some(AddressMode::Indirect),
            PTokenKind::Op => {
                let text = token.text(source);
                match text {
                    "<" => Some(AddressMode::PreDecrement),
                    ">" => Some(AddressMode::PostIncrement),
                    "*" => Some(AddressMode::AIndirect),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// Result of label resolution.
#[derive(Debug)]
pub struct ResolvedProgram {
    /// The resolved instructions
    pub instructions: Vec<ResolvedInstruction>,
    /// The entry point (from ORG or END directive), if specified
    pub entry: Option<i64>,
    /// PIN value, if specified
    pub pin: Option<i64>,
}

/// Resolves labels and expressions in expanded lines.
pub struct LabelResolver<'s> {
    source: &'s str,
    symbols: SymbolTable,
    instructions: Vec<ResolvedInstruction>,
    entry: Option<i64>,
    pin: Option<i64>,
}

impl<'s> LabelResolver<'s> {
    /// Create a new label resolver.
    pub fn new(source: &'s str) -> Self {
        Self {
            source,
            symbols: SymbolTable::new(),
            instructions: Vec::new(),
            entry: None,
            pin: None,
        }
    }

    /// Resolve all labels and expressions.
    pub fn resolve(
        source: &'s str,
        lines: &[ExpandedLine],
    ) -> PreprocessorResult<ResolvedProgram> {
        let mut resolver = LabelResolver::new(source);

        // Pass 1: Collect labels
        resolver.collect_labels(lines)?;

        // Pass 2: Resolve expressions
        resolver.resolve_expressions(lines)?;

        Ok(ResolvedProgram {
            instructions: resolver.instructions,
            entry: resolver.entry,
            pin: resolver.pin,
        })
    }

    /// Pass 1: Collect all labels and assign addresses.
    fn collect_labels(&mut self, lines: &[ExpandedLine]) -> PreprocessorResult<()> {
        let mut address: usize = 0;

        for line in lines {
            // Register all labels for this line
            for label in &line.labels {
                if self.symbols.lookup(label).is_some() {
                    return Err(PreprocessorError::LabelRedefinition(label.clone()));
                }
                self.symbols.define(label.clone(), SymbolValue::Label(address));
            }

            // Only instructions increment the address
            match &line.content {
                LineContent::Instruction { .. } => {
                    address += 1;
                }
                LineContent::Directive { kind, .. } => {
                    // Directives don't take up space
                    match kind {
                        DirectiveKind::End | DirectiveKind::Org | DirectiveKind::Pin | DirectiveKind::Assert => {}
                    }
                }
                LineContent::Empty => {}
            }
        }

        Ok(())
    }

    /// Pass 2: Resolve all expressions.
    fn resolve_expressions(&mut self, lines: &[ExpandedLine]) -> PreprocessorResult<()> {
        let mut current_address: usize = 0;

        for line in lines {
            match &line.content {
                LineContent::Instruction { tokens } => {
                    let resolved = self.resolve_instruction(tokens, current_address, line.span)?;
                    self.instructions.push(resolved);
                    current_address += 1;
                }
                LineContent::Directive { kind, args } => {
                    self.process_directive(*kind, args, current_address)?;
                }
                LineContent::Empty => {}
            }
        }

        Ok(())
    }

    /// Resolve a single instruction.
    fn resolve_instruction(
        &self,
        tokens: &[PToken],
        current_address: usize,
        span: Span,
    ) -> PreprocessorResult<ResolvedInstruction> {
        // Parse the instruction tokens
        // Format: OPCODE[.MODIFIER] [A_MODE]A_VALUE[, [B_MODE]B_VALUE]

        let mut idx = 0;

        // Skip to find opcode
        while idx < tokens.len() && tokens[idx].kind != PTokenKind::Opcode {
            idx += 1;
        }

        if idx >= tokens.len() {
            return Err(PreprocessorError::ExpressionError(
                "No opcode found in instruction".to_string()
            ));
        }

        let opcode = tokens[idx].text(self.source).to_uppercase();
        idx += 1;

        // Check for modifier (DOT followed by ident)
        let modifier = if idx < tokens.len() && tokens[idx].kind == PTokenKind::Dot {
            idx += 1;
            if idx < tokens.len() && tokens[idx].kind == PTokenKind::Ident {
                let mod_text = tokens[idx].text(self.source).to_uppercase();
                idx += 1;
                Some(mod_text)
            } else {
                None
            }
        } else {
            None
        };

        // Parse A-field
        let (a_mode, a_value, next_idx) = self.parse_field(&tokens[idx..], current_address)?;
        idx += next_idx;

        // Check for comma
        let (b_mode, b_value) = if idx < tokens.len() && tokens[idx].kind == PTokenKind::Comma {
            idx += 1;
            let (mode, value, _) = self.parse_field(&tokens[idx..], current_address)?;
            (mode, value)
        } else {
            // Default B-field
            (AddressMode::Direct, 0)
        };

        Ok(ResolvedInstruction {
            opcode,
            modifier,
            a_mode,
            a_value,
            b_mode,
            b_value,
            span,
        })
    }

    /// Parse a field (mode + value) from tokens.
    fn parse_field(
        &self,
        tokens: &[PToken],
        current_address: usize,
    ) -> PreprocessorResult<(AddressMode, i64, usize)> {
        if tokens.is_empty() {
            return Ok((AddressMode::Direct, 0, 0));
        }

        let mut idx = 0;

        // Check for addressing mode prefix
        let mode = if let Some(m) = AddressMode::from_token(&tokens[idx], self.source) {
            idx += 1;
            m
        } else {
            AddressMode::Direct
        };

        // Collect expression tokens until comma or end
        let mut expr_tokens = Vec::new();
        while idx < tokens.len() {
            let token = &tokens[idx];
            if token.kind == PTokenKind::Comma {
                break;
            }
            expr_tokens.push(token.clone());
            idx += 1;
        }

        // Evaluate the expression
        let value = self.evaluate_expression(&expr_tokens, current_address)?;

        Ok((mode, value, idx))
    }

    /// Evaluate an expression.
    fn evaluate_expression(
        &self,
        tokens: &[PToken],
        current_address: usize,
    ) -> PreprocessorResult<i64> {
        if tokens.is_empty() {
            return Ok(0);
        }

        // Simple cases first
        if tokens.len() == 1 {
            let token = &tokens[0];
            return match token.kind {
                PTokenKind::Number => {
                    let text = token.text(self.source);
                    text.parse::<i64>()
                        .map_err(|_| PreprocessorError::ExpressionError(
                            format!("Invalid number: {}", text)
                        ))
                }
                PTokenKind::Ident => {
                    let name = token.text(self.source);
                    if let Some(value) = self.symbols.lookup(name) {
                        match value {
                            SymbolValue::Label(addr) => {
                                // Labels are relative to current address
                                Ok(*addr as i64 - current_address as i64)
                            }
                            SymbolValue::ForCounter(i) => Ok(*i as i64),
                            SymbolValue::Text(text) => {
                                text.trim().parse::<i64>()
                                    .map_err(|_| PreprocessorError::ExpressionError(
                                        format!("Cannot evaluate '{}' as number", text)
                                    ))
                            }
                        }
                    } else {
                        Err(PreprocessorError::UndefinedSymbol(name.to_string()))
                    }
                }
                _ => Err(PreprocessorError::ExpressionError(
                    format!("Unexpected token: {:?}", token.kind)
                ))
            };
        }

        // Handle simple binary expressions: value OP value
        // TODO: Full expression parsing with precedence
        self.evaluate_simple_expression(tokens, current_address)
    }

    /// Evaluate a simple expression (handles basic arithmetic).
    fn evaluate_simple_expression(
        &self,
        tokens: &[PToken],
        current_address: usize,
    ) -> PreprocessorResult<i64> {
        // Try to parse as: term (op term)*
        let mut result = 0i64;
        let mut current_op: Option<&str> = None;
        let mut idx = 0;
        let mut negate_next = false;

        while idx < tokens.len() {
            let token = &tokens[idx];

            match token.kind {
                PTokenKind::Op => {
                    let op_text = token.text(self.source);
                    if current_op.is_none() && result == 0 && op_text == "-" {
                        // Unary minus at start
                        negate_next = true;
                    } else {
                        current_op = Some(op_text);
                    }
                    idx += 1;
                }
                PTokenKind::Number => {
                    let text = token.text(self.source);
                    let mut value = text.parse::<i64>()
                        .map_err(|_| PreprocessorError::ExpressionError(
                            format!("Invalid number: {}", text)
                        ))?;

                    if negate_next {
                        value = -value;
                        negate_next = false;
                    }

                    result = self.apply_op(result, value, current_op)?;
                    current_op = None;
                    idx += 1;
                }
                PTokenKind::Ident => {
                    let name = token.text(self.source);
                    let mut value = if let Some(sym_value) = self.symbols.lookup(name) {
                        match sym_value {
                            SymbolValue::Label(addr) => *addr as i64 - current_address as i64,
                            SymbolValue::ForCounter(i) => *i as i64,
                            SymbolValue::Text(text) => {
                                text.trim().parse::<i64>()
                                    .map_err(|_| PreprocessorError::ExpressionError(
                                        format!("Cannot evaluate '{}' as number", text)
                                    ))?
                            }
                        }
                    } else {
                        return Err(PreprocessorError::UndefinedSymbol(name.to_string()));
                    };

                    if negate_next {
                        value = -value;
                        negate_next = false;
                    }

                    result = self.apply_op(result, value, current_op)?;
                    current_op = None;
                    idx += 1;
                }
                PTokenKind::LParen => {
                    // Find matching RParen
                    let paren_start = idx + 1;
                    let mut depth = 1;
                    idx += 1;
                    while idx < tokens.len() && depth > 0 {
                        match tokens[idx].kind {
                            PTokenKind::LParen => depth += 1,
                            PTokenKind::RParen => depth -= 1,
                            _ => {}
                        }
                        if depth > 0 {
                            idx += 1;
                        }
                    }

                    if depth != 0 {
                        return Err(PreprocessorError::ExpressionError(
                            "Unmatched parenthesis".to_string()
                        ));
                    }

                    // Recursively evaluate the parenthesized expression
                    let inner_tokens = &tokens[paren_start..idx];
                    let mut inner_value = self.evaluate_simple_expression(inner_tokens, current_address)?;

                    if negate_next {
                        inner_value = -inner_value;
                        negate_next = false;
                    }

                    result = self.apply_op(result, inner_value, current_op)?;
                    current_op = None;
                    idx += 1; // Skip RParen
                }
                _ => {
                    idx += 1; // Skip unknown tokens
                }
            }
        }

        Ok(result)
    }

    /// Apply a binary operator.
    fn apply_op(&self, left: i64, right: i64, op: Option<&str>) -> PreprocessorResult<i64> {
        match op {
            None => Ok(right), // First operand
            Some("+") => Ok(left + right),
            Some("-") => Ok(left - right),
            Some("*") => Ok(left * right),
            Some("/") => {
                if right == 0 {
                    Err(PreprocessorError::ExpressionError("Division by zero".to_string()))
                } else {
                    Ok(left / right)
                }
            }
            Some("%") => {
                if right == 0 {
                    Err(PreprocessorError::ExpressionError("Modulo by zero".to_string()))
                } else {
                    Ok(left % right)
                }
            }
            Some(op) => Err(PreprocessorError::ExpressionError(
                format!("Unknown operator: {}", op)
            ))
        }
    }

    /// Process a directive.
    fn process_directive(
        &mut self,
        kind: DirectiveKind,
        args: &[PToken],
        current_address: usize,
    ) -> PreprocessorResult<()> {
        match kind {
            DirectiveKind::End => {
                if !args.is_empty() {
                    // END label - sets entry point
                    let entry = self.evaluate_expression(args, current_address)?;
                    self.entry = Some(entry);
                }
            }
            DirectiveKind::Org => {
                if !args.is_empty() {
                    let org = self.evaluate_expression(args, current_address)?;
                    self.entry = Some(org);
                }
            }
            DirectiveKind::Pin => {
                if !args.is_empty() {
                    let pin = self.evaluate_expression(args, current_address)?;
                    self.pin = Some(pin);
                }
            }
            DirectiveKind::Assert => {
                // TODO: Evaluate assertion and error if false
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::preprocessor::expander::Expander;
    use crate::asm::preprocessor::block_builder::build_blocks;
    use crate::asm::preprocessor::lexer::Lexer;
    use crate::asm::preprocessor::normalize::NormalizedWarriorFile;

    fn resolve_source(source: &str) -> PreprocessorResult<ResolvedProgram> {
        let mut lexer = Lexer::new(source);
        lexer.lex_to_end()?;
        let tokens = lexer.tokens();
        let normalized = NormalizedWarriorFile::from_tokens(tokens.clone())?;
        let blocks = build_blocks(&tokens, normalized.lines(), source)?;
        let expanded = Expander::expand(source, &blocks, &tokens, normalized.lines())?;
        LabelResolver::resolve(source, &expanded)
    }

    #[test]
    fn test_simple_instruction() {
        let source = "mov 1, 2\n";
        let program = resolve_source(source).unwrap();

        assert_eq!(program.instructions.len(), 1);
        let inst = &program.instructions[0];
        assert_eq!(inst.opcode, "MOV");
        assert_eq!(inst.a_value, 1);
        assert_eq!(inst.b_value, 2);
    }

    #[test]
    fn test_immediate_mode() {
        let source = "mov #5, 2\n";
        let program = resolve_source(source).unwrap();

        assert_eq!(program.instructions.len(), 1);
        let inst = &program.instructions[0];
        assert_eq!(inst.a_mode, AddressMode::Immediate);
        assert_eq!(inst.a_value, 5);
    }

    #[test]
    fn test_label_forward_reference() {
        let source = "jmp target\ntarget mov 0, 0\n";
        let program = resolve_source(source).unwrap();

        assert_eq!(program.instructions.len(), 2);
        let jmp = &program.instructions[0];
        assert_eq!(jmp.opcode, "JMP");
        assert_eq!(jmp.a_value, 1); // target is 1 instruction ahead
    }

    #[test]
    fn test_label_backward_reference() {
        let source = "start mov 0, 0\njmp start\n";
        let program = resolve_source(source).unwrap();

        assert_eq!(program.instructions.len(), 2);
        let jmp = &program.instructions[1];
        assert_eq!(jmp.opcode, "JMP");
        assert_eq!(jmp.a_value, -1); // start is 1 instruction behind
    }

    #[test]
    fn test_label_redefinition_error() {
        let source = "label mov 0, 0\nlabel dat 1, 1\n";
        let result = resolve_source(source);

        assert!(matches!(result, Err(PreprocessorError::LabelRedefinition(_))));
    }

    #[test]
    fn test_arithmetic_expression() {
        let source = "mov 1+2, 5-3\n";
        let program = resolve_source(source).unwrap();

        let inst = &program.instructions[0];
        assert_eq!(inst.a_value, 3);
        assert_eq!(inst.b_value, 2);
    }

    #[test]
    fn test_end_directive() {
        let source = "start mov 0, 0\ndat 1, 1\nend start\n";
        let program = resolve_source(source).unwrap();

        assert_eq!(program.instructions.len(), 2);
        assert!(program.entry.is_some());
    }

    fn load_warrior(name: &str) -> String {
        let warriors_dir = std::env::current_dir().unwrap().join("warriors");
        let warrior_path = warriors_dir.join(format!("{}.red", name));
        std::fs::read_to_string(warrior_path).unwrap()
    }

    macro_rules! snapshot_warrior_resolve {
        ($name:ident) => {
            mod $name {
                use super::*;

                #[test]
                fn resolve_snapshot() {
                    let content = load_warrior(stringify!($name));
                    let result = resolve_source(&content);
                    let display: Vec<String> = match result {
                        Ok(program) => {
                            let mut lines: Vec<String> = program.instructions.iter()
                                .enumerate()
                                .map(|(i, inst)| format!("{:03}: {:?}", i, inst))
                                .collect();
                            if let Some(entry) = program.entry {
                                lines.push(format!("ENTRY: {}", entry));
                            }
                            lines
                        }
                        Err(e) => vec![format!("Error: {}", e)],
                    };
                    insta::assert_debug_snapshot!(display);
                }
            }
        };
    }

    snapshot_warrior_resolve!(validate);
    snapshot_warrior_resolve!(test_eval);
}
