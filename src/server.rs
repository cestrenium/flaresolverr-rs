//! HTTP server: axum router and the three endpoint handlers.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::AppState;
use crate::api::{HealthResponse, Request, ServiceInfo};
use crate::dispatch::handle_command;
use crate::error::{ApiError, ms_now};

/// Maximum request body size (1 MiB), matching FlareSolverr.
const MAX_BODY: usize = 1 << 20;

/// Build the application router.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/", get(service_info).post(v1_command))
        .route("/health", get(health))
        .route("/v1", post(v1_command))
        .layer(axum::middleware::from_fn(crate::auth::bearer_auth))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// `GET /` — service information.
async fn service_info(State(state): State<AppState>) -> Json<ServiceInfo> {
    Json(ServiceInfo {
        msg: "FlareSolverr is ready!".to_string(),
        version: crate::VERSION.to_string(),
        user_agent: state
            .solver
            .user_agent()
            .unwrap_or("cfsolve (native solver)")
            .to_string(),
    })
}

/// `GET /health` — health check.
async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let now = ms_now();
    Json(HealthResponse {
        status: "ok".to_string(),
        message: "FlareSolverr is ready".to_string(),
        version: crate::VERSION.to_string(),
        user_agent: state
            .solver
            .user_agent()
            .unwrap_or("cfsolve (native solver)")
            .to_string(),
        start_timestamp: state.started_at_ms,
        end_timestamp: now,
    })
}

/// `POST /v1` (and legacy `POST /`) — the main command endpoint.
async fn v1_command(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<crate::api::Response>, ApiError> {
    let start_ms = ms_now();

    // Content-Type check (strict by default).
    if state.config.strict_content_type {
        let ct = headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let mime = ct.split(';').next().unwrap_or("").trim();
        if !mime.eq_ignore_ascii_case("application/json") {
            return Err(ApiError::WrongContentType);
        }
    }

    // Body size.
    if body.len() > MAX_BODY {
        return Err(ApiError::InvalidValue {
            field: "body",
            reason: "exceeds maximum size of 1 MiB".to_string(),
        });
    }

    // Parse JSON.
    let req: Request =
        serde_json::from_slice(&body).map_err(|e| ApiError::InvalidJson(e.to_string()))?;

    // Validate.
    req.validate()?;

    // Dispatch.
    let mut resp = handle_command(&req, &state).await?;
    // Use the request's start timestamp for accuracy.
    resp.start_timestamp = start_ms;
    Ok(Json(resp))
}
