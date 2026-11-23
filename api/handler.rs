//! Vercel Docker deployment — standalone axum HTTP server.
//!
//! Binds to 0.0.0.0:$PORT (Vercel's container port). The cfsolve profile is
//! embedded at compile time; sessions are stored in Upstash Redis via REST API.
//! Bearer token auth is optional via FLARESOLVERR_AUTH_TOKEN env var.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::{routing::get, Json, Router};
use serde_json::Value;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use flaresolverr_rs::api::{ok_response, Request as FsRequest, DEFAULT_SESSION_TTL_MINUTES};
use flaresolverr_rs::backend::{
    extract_user_agent_from_json, CfsolveSolver, SolveOptions, Solver,
};
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::{ApiError, ms_now};
use flaresolverr_rs::session_redis::RedisSessionRegistry;
use flaresolverr_rs::VERSION;

/// Embed the cfsolve profile and answer files at compile time.
const PROFILE_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios.json");
const ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/answers.json");
const CHALLENGE_PAGE_ANSWERS_JSON: &str =
    include_str!("../cfsolve/profiles/safari-26-ios/challenge-page-answers.json");

const MAX_BODY: usize = 1 << 20;

/// Build a cfsolve Browser from embedded profile data (no filesystem IO).
fn build_browser() -> cfsolve::Browser {
    let fingerprint: Value =
        serde_json::from_str(PROFILE_JSON).expect("embedded profile is valid JSON");
    let answers: cfsolve::Answers =
        serde_json::from_str(ANSWERS_JSON).expect("embedded answers are valid JSON");
    let challenge_page_answers: cfsolve::Answers =
        serde_json::from_str(CHALLENGE_PAGE_ANSWERS_JSON)
            .expect("embedded challenge-page answers are valid JSON");
    cfsolve::Browser::try_new(fingerprint, Some(answers), Some(challenge_page_answers))
        .expect("failed to build embedded cfsolve Browser")
}

#[derive(Clone)]
struct HandlerState {
    solver: Arc<dyn Solver>,
    redis: Option<Arc<RedisSessionRegistry>>,
    config: Config,
}

fn check_auth(headers: &HeaderMap) -> bool {
    let expected = std::env::var("FLARESOLVERR_AUTH_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    match expected {
        None => true,
        Some(token) => {
            let auth_header = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if let Some(provided) = auth_header.strip_prefix("Bearer ") {
                provided == token
            } else {
                false
            }
        }
    }
}

async fn service_info(State(state): State<HandlerState>) -> Json<Value> {
    let ua = state
        .solver
        .user_agent()
        .unwrap_or("cfsolve (native solver)")
        .to_string();
    Json(serde_json::json!({
        "msg": "FlareSolverr is ready!",
        "version": VERSION,
        "userAgent": ua,
    }))
}

async fn health() -> Json<Value> {
    let now = ms_now();
    Json(serde_json::json!({
        "status": "ok",
        "message": "FlareSolverr is ready",
        "version": VERSION,
        "startTimestamp": now,
        "endTimestamp": now,
    }))
}

async fn v1_command(
    State(state): State<HandlerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_auth(&headers) {
        let json = serde_json::json!({
            "status": "error",
            "message": "Unauthorized: invalid or missing Bearer token",
            "version": VERSION,
        });
        return Response::builder()
            .status(401)
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(json.to_string()))
            .unwrap();
    }

    if body.len() > MAX_BODY {
        return json_response(error_json("body exceeds maximum size of 1 MiB"));
    }

    let fs_req: FsRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => {
            let err = ApiError::InvalidJson(e.to_string());
            return json_response(error_response(&err));
        }
    };

    if let Err(e) = fs_req.validate() {
        return json_response(error_response(&e));
    }

    match handle_command(&fs_req, &state).await {
        Ok(json) => json_response(json),
        Err(e) => json_response(error_response(&e)),
    }
}

async fn handle_command(req: &FsRequest, state: &HandlerState) -> Result<Value, ApiError> {
    let start_ms = ms_now();
    match req.cmd.as_str() {
        "request.get" | "request.post" => handle_request(req, state, start_ms).await,
        "sessions.create" => {
            let redis = state
                .redis
                .as_ref()
                .ok_or(ApiError::Internal("Redis not configured".into()))?;
            let proxy = state.config.proxy.clone();
            let id = redis
                .create(req.session.clone(), req.session_ttl_minutes, proxy)
                .await?;
            Ok(serde_json::to_value(ok_response(
                "Session created successfully",
                start_ms,
                None,
                Some(vec![id]),
            ))
            .unwrap())
        }
        "sessions.list" => {
            let redis = state
                .redis
                .as_ref()
                .ok_or(ApiError::Internal("Redis not configured".into()))?;
            let ids = redis.list().await?;
            Ok(serde_json::to_value(ok_response(
                "Session list retrieved",
                start_ms,
                None,
                Some(ids),
            ))
            .unwrap())
        }
        "sessions.destroy" => {
            let redis = state
                .redis
                .as_ref()
                .ok_or(ApiError::Internal("Redis not configured".into()))?;
            let id = req
                .session
                .as_deref()
                .ok_or(ApiError::MissingField("session"))?;
            redis.destroy(id).await?;
            Ok(serde_json::to_value(ok_response(
                "Session destroyed successfully",
                start_ms,
                None,
                None,
            ))
            .unwrap())
        }
        other => Err(ApiError::UnknownCommand(other.to_string())),
    }
}

async fn handle_request(
    req: &FsRequest,
    state: &HandlerState,
    start_ms: i64,
) -> Result<Value, ApiError> {
    req.validate()?;

    let (proxy, existing_cookies) = if let Some(sid) = &req.session {
        let redis = state
            .redis
            .as_ref()
            .ok_or(ApiError::Internal("Redis not configured".into()))?;
        let session = redis.get(sid).await?;
        (session.proxy.clone(), session.cookies.clone())
    } else {
        (state.config.proxy.clone(), Vec::new())
    };

    let options = SolveOptions { proxy };
    let ua = state
        .solver
        .user_agent()
        .unwrap_or("cfsolve (native solver)")
        .to_string();

    let has_clearance = existing_cookies
        .iter()
        .any(|c| c.name == "cf_clearance" && !c.value.is_empty());

    if has_clearance {
        let fetch_result = state
            .solver
            .fetch_with_cookies(&req.url, &existing_cookies, &ua, &options)
            .await;
        if let Ok(result) = fetch_result {
            if result.status != 403 && result.status != 429 && result.status != 503 {
                let solution = serde_json::json!({
                    "url": result.url,
                    "status": result.status,
                    "response": result.html,
                    "cookies": existing_cookies,
                    "userAgent": ua,
                });
                let resp = ok_response(
                    "Challenge solved successfully",
                    start_ms,
                    Some(serde_json::from_value(solution).unwrap()),
                    None,
                );
                return Ok(serde_json::to_value(resp).unwrap());
            }
        }
    }

    let timeout_ms = req.effective_timeout_ms();
    let solve = state.solver.solve_url(&req.url, &options);
    let result =
        match tokio::time::timeout(Duration::from_millis(timeout_ms as u64), solve).await {
            Ok(inner) => inner.map_err(ApiError::Backend),
            Err(_) => return Err(ApiError::Timeout),
        };

    let result = result?;
    if let Some(sid) = &req.session {
        if let Some(redis) = &state.redis {
            redis.store_cookies(sid, result.cookies.clone()).await?;
        }
    }

    let solution = serde_json::json!({
        "url": result.url,
        "status": result.status,
        "response": result.html,
        "cookies": result.cookies,
        "userAgent": result.user_agent,
    });
    let resp = ok_response(
        "Challenge solved successfully",
        start_ms,
        Some(serde_json::from_value(solution).unwrap()),
        None,
    );
    Ok(serde_json::to_value(resp).unwrap())
}

fn error_response(err: &ApiError) -> Value {
    let now = ms_now();
    serde_json::json!({
        "status": "error",
        "message": err.message(),
        "startTimestamp": now,
        "endTimestamp": now,
        "version": VERSION,
    })
}

fn error_json(msg: &str) -> Value {
    let now = ms_now();
    serde_json::json!({
        "status": "error",
        "message": msg,
        "startTimestamp": now,
        "endTimestamp": now,
        "version": VERSION,
    })
}

fn json_response(json: Value) -> Response {
    Response::builder()
        .status(200)
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(json.to_string()))
        .unwrap()
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(80);

    tracing::info!(version = VERSION, port, "flaresolverr-rs starting (Docker)");

    // Build the embedded cfsolve Browser
    let browser = build_browser();
    let ua = extract_user_agent_from_json(PROFILE_JSON).unwrap_or_default();
    let solver: Arc<dyn Solver> = Arc::new(CfsolveSolver {
        browser: Arc::new(browser),
        user_agent: ua,
    });
    tracing::info!("cfsolve backend ready");

    // Build Redis session registry from env
    let ttl = Duration::from_secs((DEFAULT_SESSION_TTL_MINUTES as u64) * 60);
    let redis = RedisSessionRegistry::from_env(ttl).map(Arc::new);
    if redis.is_some() {
        tracing::info!("Redis session persistence enabled");
    } else {
        tracing::warn!("Redis not configured — sessions will not persist");
    }

    let config = Config::default();
    let state = HandlerState {
        solver,
        redis,
        config,
    };

    let app = Router::new()
        .route("/", get(service_info).post(v1_command))
        .route("/health", get(health))
        .route("/v1", axum::routing::post(v1_command))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let address: std::net::SocketAddr = ([0, 0, 0, 0], port).into();
    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
    tracing::info!(%address, "HTTP server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .unwrap();

    tracing::info!("shutdown complete");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
