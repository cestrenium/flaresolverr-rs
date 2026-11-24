//! Error types and conversion from `cfsolve::Error` into FlareSolverr-compatible
//! API responses.
//!
//! Application-level errors return HTTP 200 with `status:"error"` in the JSON
//! body (matching FlareSolverr client expectations). Only content-type/method
//! mismatches use non-200 status codes.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::api::ErrorResponse;

/// A backend-specific failure, surfaced as an application error.
#[derive(Debug, Clone)]
pub enum BackendError {
    /// A network failure (DNS, connection refused, TLS, etc.).
    Network(String),
    /// The target returned an error status with no challenge.
    Blocked(u16),
    /// The page was not a Cloudflare challenge.
    NotChallenged,
    /// Cloudflare rejected the challenge response at `stage`.
    Rejected { stage: String },
    /// The challenge type is not supported by the backend.
    Unsupported(String),
    /// Any other backend failure.
    Other(String),
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(detail) => write!(f, "Unable to connect to target — {detail}"),
            Self::Blocked(s) => {
                write!(
                    f,
                    "Target returned an error (status {s}) without a challenge"
                )
            }
            Self::NotChallenged => write!(f, "The page did not present a Cloudflare challenge"),
            Self::Rejected { stage } => {
                write!(f, "Cloudflare rejected the challenge response at {stage}")
            }
            Self::Unsupported(_) => write!(f, "The challenge type is not supported by the backend"),
            Self::Other(_) => write!(f, "Challenge could not be solved"),
        }
    }
}

/// Convert a `cfsolve::Error` into a `BackendError`.
pub fn from_cfsolve_error(err: cfsolve::Error) -> BackendError {
    match err {
        cfsolve::Error::Network(e) => BackendError::Network(format!("{e:#}")),
        cfsolve::Error::Blocked { status } => BackendError::Blocked(status.as_u16()),
        cfsolve::Error::NotChallenged => BackendError::NotChallenged,
        cfsolve::Error::Rejected { stage, error: e } => BackendError::Rejected {
            stage: format!("{stage:?} ({e:#})"),
        },
        cfsolve::Error::Unsupported(e) => BackendError::Unsupported(format!("{e:#}")),
        cfsolve::Error::Challenged { status } => {
            BackendError::Network(format!("page is a challenge page (status {status})"))
        }
        cfsolve::Error::Config(e) => BackendError::Other(format!("config: {e:#}")),
        // cfsolve::Error is #[non_exhaustive]; future variants map to Other.
        other => BackendError::Other(format!("{other:#}")),
    }
}

/// An API-level error. Converts into an axum `Response` (HTTP 200 with a JSON
/// error body, except for `WrongContentType`/`MethodNotAllowed`).
#[derive(Debug)]
pub enum ApiError {
    // Request validation
    InvalidJson(String),
    MissingField(&'static str),
    InvalidValue { field: &'static str, reason: String },
    UnknownCommand(String),
    WrongContentType,
    MethodNotAllowed,

    // Session errors
    SessionNotFound,
    SessionAlreadyExists,
    TooManySessions,
    SessionBusy,

    // Backend errors
    Backend(BackendError),
    UnsupportedOperation(&'static str),
    Timeout,

    // Internal
    Internal(String),
}

impl ApiError {
    /// The human-readable message placed in the JSON `message` field.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidJson(d) => format!("Invalid JSON request: {d}"),
            Self::MissingField(f) => format!("{f} is required"),
            Self::InvalidValue { field, reason } => format!("{field}: {reason}"),
            Self::UnknownCommand(c) => format!("Unknown command: {c:?}"),
            Self::WrongContentType => "Content-Type must be application/json".to_string(),
            Self::MethodNotAllowed => "Method not allowed".to_string(),
            Self::SessionNotFound => "Session not found or expired".to_string(),
            Self::SessionAlreadyExists => "Session already exists.".to_string(),
            Self::TooManySessions => "maximum number of sessions reached".to_string(),
            Self::SessionBusy => {
                "Session is busy: timed out waiting for the previous request on this session"
                    .to_string()
            }
            Self::Backend(b) => b.to_string(),
            Self::UnsupportedOperation(op) => format!("Unsupported operation: {op}"),
            Self::Timeout => "Request timed out".to_string(),
            Self::Internal(msg) => format!("Internal error: {msg}"),
        }
    }

    /// The HTTP status code. Most errors are HTTP 200 (status in JSON body);
    /// only content-type/method mismatches use 415/405.
    pub fn http_status(&self) -> StatusCode {
        match self {
            Self::WrongContentType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            _ => StatusCode::OK,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let now = ms_now();
        let body = ErrorResponse {
            status: "error".to_string(),
            message: self.message(),
            start_timestamp: now,
            end_timestamp: now,
            version: crate::VERSION.to_string(),
        };
        let status = self.http_status();
        (status, Json(json!(body))).into_response()
    }
}

/// Current Unix time in milliseconds.
pub fn ms_now() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
