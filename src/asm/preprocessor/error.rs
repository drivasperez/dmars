use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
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
    #[error("Expected token: {0:?}")]
    ExpectedToken(crate::asm::preprocessor::lexer::PTokenKind),
    #[error("Unexpected token: expected {expected:?}, found {found:?}")]
    UnexpectedToken {
        expected: crate::asm::preprocessor::lexer::PTokenKind,
        found: crate::asm::preprocessor::lexer::PTokenKind,
    },
}

pub type PreprocessorResult<T> = Result<T, PreprocessorError>;
