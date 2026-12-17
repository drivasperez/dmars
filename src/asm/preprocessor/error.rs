use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PreprocessorError {
    #[error("Unexpected end of file")]
    UnexpectedEof,
    #[error("Unexpected token: '{0}'")]
    UnexpectedChar(char),
    #[error("Unknown keyword")]
    UnknownKeyword,
    #[error("Unterminated FOR block")]
    UnterminatedFor,
    #[error("Unexpected ROF")]
    UnexpectedRof,
    #[error("Expected ROF")]
    ExpectedRof,
    #[error("Malformed EQU directive")]
    MalformedEquDirective,
    #[error("Malformed FOR directive")]
    MalformedForDirective,
    #[error("Expected token: {0:?}")]
    ExpectedToken(crate::asm::preprocessor::lexer::PTokenKind),
    #[error("Unexpected token: expected {expected:?}, found {found:?}")]
    UnexpectedToken {
        expected: crate::asm::preprocessor::lexer::PTokenKind,
        found: crate::asm::preprocessor::lexer::PTokenKind,
    },
    #[error("Circular EQU definition: '{0}'")]
    CircularEquDefinition(String),
    #[error("Undefined symbol: '{0}'")]
    UndefinedSymbol(String),
    #[error("Expression error: {0}")]
    ExpressionError(String),
    #[error("FOR count must be non-negative, got {0}")]
    NegativeForCount(i64),
    #[error("Label redefinition: '{0}'")]
    LabelRedefinition(String),
    #[error("Invalid FOR counter name")]
    InvalidForCounterName,
    #[error("Expansion exceeded line budget ({0}); FOR/macro expansion blew up")]
    ExpansionBudgetExceeded(usize),
    #[error("FOR nesting depth exceeded limit ({0})")]
    ExpansionDepthExceeded(usize),
    /// `;assert <expr>` evaluated to 0. pmars rejects the warrior in this
    /// case — typically a `;assert CORESIZE==<N>` pinned to a hill that
    /// the assembler isn't configured for.
    #[error("Assertion failed: ;assert {expr}")]
    AssertEvaluatedFalse { expr: String },
}

pub type PreprocessorResult<T> = Result<T, PreprocessorError>;
