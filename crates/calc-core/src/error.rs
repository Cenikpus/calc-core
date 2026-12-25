use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CalcError {
    #[error("parse error at position {pos}: {message}")]
    Parse { pos: usize, message: String },
    #[error("division by zero")]
    DivisionByZero,
    #[error("domain error: {0}")]
    DomainError(String),
    #[error("non-finite number")]
    NonFiniteNumber,
    #[error("precision out of range: {0} digits (expected 1..=200)")]
    PrecisionOutOfRange(u32),
    #[error("exponent too large")]
    PowTooLarge,
    #[error("undefined variable: {0}")]
    UndefinedVariable(String),
    #[error("undefined function: {0}")]
    UndefinedFunction(String),
    #[error("function {name} expects {expected} argument(s), got {got}")]
    ArityMismatch {
        name: String,
        expected: usize,
        got: usize,
    },
    #[error("recursion limit exceeded")]
    RecursionLimit,
    #[error("stack underflow")]
    StackUnderflow,
    #[error("unsupported CAS operation: {0}")]
    Unsupported(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("step limit exceeded")]
    StepLimit,
}
