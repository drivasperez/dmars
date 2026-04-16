mod cursor;
pub mod encoder;
pub mod listing;
pub mod preprocessor;
mod types;

use listing::ListingOutput;

#[derive(Debug, thiserror::Error)]
pub enum AssembleError {
    #[error(transparent)]
    Preprocessor(#[from] preprocessor::error::PreprocessorError),
    #[error(transparent)]
    Encode(#[from] encoder::EncodeError),
}

/// Top-level entry point: source text → fully assembled listing.
/// Runs the pipeline lex → normalise → build blocks → expand → encode.
pub fn assemble(source: &str) -> Result<ListingOutput, AssembleError> {
    assemble_with(source, encoder::Config::default())
}

pub fn assemble_with(
    source: &str,
    config: encoder::Config,
) -> Result<ListingOutput, AssembleError> {
    let mut lexer = preprocessor::lexer::Lexer::new(source);
    lexer.lex_to_end()?;
    let tokens = lexer.tokens();
    let normalized = preprocessor::normalize::NormalizedWarriorFile::from_tokens(tokens.clone())?;
    let blocks = preprocessor::block_builder::build_blocks(&tokens, normalized.lines(), source)?;
    let predefined = config.predefined();
    let program = preprocessor::expander::expand_with_predefined(
        source,
        &blocks,
        &tokens,
        normalized.lines(),
        &predefined,
    )?;
    Ok(encoder::encode(&program, config)?)
}
