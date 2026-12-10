//! Error types produced by metadata lookups.
use thiserror::Error;

/// Result of a metadata operation.
pub type Result<T> = std::result::Result<T, Error>;

/// A metadata provider or query failure.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// The HTTP transport failed. The request URL is removed from the source error.
    #[error("http request failed")]
    Http(#[source] reqwest::Error),
    /// The provider returned an unsuccessful HTTP status.
    #[error("unexpected http status {0}")]
    Status(u16),
    /// The supplied query identifiers or episode coordinates are invalid.
    #[error("invalid query: {0}")]
    InvalidQuery(String),
    /// A provider returned data outside its supported response format.
    #[error("invalid response: {0}")]
    InvalidResponse(&'static str),
    /// A provider response could not be decoded as JSON.
    #[error("invalid JSON response")]
    Json(#[from] serde_json::Error),
    /// A provider exceeded the scraper deadline.
    #[error("provider timed out")]
    Timeout,
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}
