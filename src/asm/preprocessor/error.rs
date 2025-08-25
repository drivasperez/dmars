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
}

pub type PreprocessorResult<T> = Result<T, PreprocessorError>;
