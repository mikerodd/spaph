//! Structured application errors shared by every adapter.
//!
//! `spaph-app` use cases return [`AppError`]; the CLI and web adapters decide
//! how to present each variant (text, HTTP status, ...).

use spaph_types::SpaphError;

/// An application-level failure with a stable category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    /// A plugin, preset, session, scene or file does not exist.
    NotFound(String),
    /// The request clashes with existing state (duplicate name, non-loadable session...).
    Conflict(String),
    /// The request is malformed or not supported.
    Invalid(String),
    /// An unexpected engine, I/O or configuration failure.
    Internal(String),
}

impl AppError {
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::Conflict(m) | Self::Invalid(m) | Self::Internal(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for AppError {}

impl From<SpaphError> for AppError {
    fn from(e: SpaphError) -> Self {
        let text = e.to_string();
        match e {
            SpaphError::NotFound(m) => Self::NotFound(m),
            SpaphError::Io(_)
            | SpaphError::Json(_)
            | SpaphError::Audio(_)
            | SpaphError::Config(_) => Self::Internal(text),
            SpaphError::Plugin(_) => Self::Invalid(text),
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<String> for AppError {
    fn from(e: String) -> Self {
        Self::Invalid(e)
    }
}

/// Result alias for application use cases.
pub type AppResult<T> = std::result::Result<T, AppError>;
