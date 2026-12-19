//! Error types for raw Bot API 10.x calls.

use std::fmt;

use teloxide::{ApiError, RequestError};

/// Failure of a raw Bot API call: HTTP status (when a response was received) plus
/// the matching [`teloxide::RequestError`] with all URLs stripped.
#[derive(Debug)]
pub struct RawTelegramError {
    pub http_status: Option<u16>,
    pub request_error: RequestError,
}

impl fmt::Display for RawTelegramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "telegram raw call failed (status={:?}): {}",
            self.http_status, self.request_error
        )
    }
}

impl std::error::Error for RawTelegramError {}

impl From<RawTelegramError> for RequestError {
    fn from(err: RawTelegramError) -> Self {
        err.request_error
    }
}

impl RawTelegramError {
    /// True for transient failures (429, network/IO, 5xx) that are safe to retry later;
    /// permanent 4xx and JSON decode failures return `false`.
    pub fn is_retryable(&self) -> bool {
        matches!(
            &self.request_error,
            RequestError::RetryAfter(_) | RequestError::Network(_) | RequestError::Io(_)
        ) || self.http_status.is_some_and(|status| status >= 500)
    }

    /// True when Telegram rejected a 400 request specifically because ephemeral messages
    /// are not supported (excluding entity-parsing errors).
    pub fn is_unsupported_ephemeral(&self) -> bool {
        if self.http_status != Some(400) {
            return false;
        }
        let RequestError::Api(ApiError::Unknown(desc)) = &self.request_error else {
            return false;
        };
        let lower = desc.to_ascii_lowercase();
        !lower.contains("parse entities")
            && (lower.contains("ephemeral") || lower.contains("not supported"))
    }

    /// True when Telegram rejected a request because the Bot API method does not exist
    /// (HTTP 404 or an explicit "method not found" / "unknown method" error; never matches
    /// unrelated 400 errors like "chat not found" or "message thread not found").
    pub fn is_unsupported_method(&self) -> bool {
        if self.http_status == Some(404) {
            return true;
        }
        let RequestError::Api(ApiError::Unknown(desc)) = &self.request_error else {
            return false;
        };
        let lower = desc.to_ascii_lowercase();
        lower.contains("method not found") || lower.contains("unknown method")
    }
}
