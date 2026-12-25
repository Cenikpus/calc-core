use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CalcError {
    #[error("parse error at position {pos}: {message}")]
    Parse { pos: usize, message: String },
}
