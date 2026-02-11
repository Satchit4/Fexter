use thiserror::Error;

#[derive(Debug, Error)]
pub enum FexterError {
    #[error("config error: {0}")]
    Config(String),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("date parse error: {0}")]
    DateParse(#[from] chrono::ParseError),

    #[error("invalid input: {0}")]
    Validation(String),

    #[error("missing data: {0}")]
    MissingData(String),
}

pub type Result<T> = std::result::Result<T, FexterError>;
