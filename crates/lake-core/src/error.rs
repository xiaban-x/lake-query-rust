use thiserror::Error;

/// 统一错误类型
#[derive(Error, Debug)]
pub enum LakeError {
    #[error("Storage error: {0}")]
    Storage(String),

    #[error("Query engine error: {0}")]
    Engine(String),

    #[error("Ingestion error: {0}")]
    Ingest(String),

    #[error("Metadata error: {0}")]
    Metadata(String),

    #[error("SQL parse error: {0}")]
    SqlParse(String),

    #[error("Table not found: {0}")]
    TableNotFound(String),

    #[error("Invalid configuration: {0}")]
    Config(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Internal error: {0}")]
    Internal(String),
}

pub type LakeResult<T> = Result<T, LakeError>;
