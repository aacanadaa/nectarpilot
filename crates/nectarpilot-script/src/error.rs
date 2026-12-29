use thiserror::Error;

#[derive(Debug, Error)]
pub enum ScriptError {
    #[error("yaml error: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid pattern: {0}")]
    Invalid(String),
}
