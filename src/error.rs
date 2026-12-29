use thiserror::Error;

/// Errors returned by the MiniDb storage engine.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("data corruption detected: {0}")]
    Corruption(String),

    #[error("invalid SSTable format: {0}")]
    InvalidFormat(String),

    #[error("manifest serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("invalid option: {0}")]
    InvalidOption(String),
}

pub type Result<T> = std::result::Result<T, DbError>;
