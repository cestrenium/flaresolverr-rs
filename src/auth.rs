//! Optional Bearer token authentication middleware.
//!
//! When `FLARESOLVERR_AUTH_TOKEN` env var is set, all requests to `/v1` must
//! include `Authorization: Bearer <token>`. If the env var is not set, auth
//! is disabled (open access, same as FlareSolverr default).

use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;

/// Extract the expected token from the environment at startup.
pub fn expected_token() -> Option<String> {
    std::env::var("FLARESOLVERR_AUTH_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Middleware: check Bearer token if `FLARESOLVERR_AUTH_TOKEN` is set.
pub async fn bearer_auth(req: Request, next: Next) -> Response {
    let expected = expected_token();

    // If no token is configured, skip auth.
    let expected = match expected {
        Some(t) => t,
        None => return next.run(req).await,
    };

    // Check the Authorization header.
    let auth_header = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if let Some(provided) = auth_header.strip_prefix("Bearer ")
        && provided == expected
    {
        return next.run(req).await;
    }

    // Auth failed.
    let body = serde_json::json!({
        "status": "error",
        "message": "Unauthorized: invalid or missing Bearer token",
        "version": crate::VERSION,
    });
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}
