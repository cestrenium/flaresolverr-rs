//! Vercel serverless handler — single entry point for all routes.
//!
//! Uses the official Vercel Rust runtime (vercel_runtime v2 with axum feature)
//! to run an axum Router as a serverless function. All paths are rewritten
//! to /api/handler via vercel.json.
//!
//! The cfsolve profile is embedded at compile time; sessions are stored in
//! Upstash Redis via REST API.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::{Json, Router};
use serde_json::Value;
use tokio::sync::Mutex;
use tower::ServiceBuilder;
use vercel_runtime::Error;
use vercel_runtime::axum::VercelLayer;

use flaresolverr_rs::VERSION;
use flaresolverr_rs::api::{DEFAULT_SESSION_TTL_MINUTES, Request as FsRequest, ok_response};
use flaresolverr_rs::backend::{CfsolveSolver, SolveOptions, Solver, extract_user_agent_from_json};
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::{ApiError, ms_now};
use flaresolverr_rs::session_redis::RedisSessionRegistry;

const PROFILE_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios.json");
const ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/answers.json");
const CHALLENGE_PAGE_ANSWERS_JSON: &str =
    include_str!("../cfsolve/profiles/safari-26-ios/challenge-page-answers.json");

const MAX_BODY: usize = 1 << 20;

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
    /// Per-host solve locks. Concurrent requests to a host that starts
    /// challenging wait for a single solve instead of each running their own.
    /// Borrowed from parasol and byeflare's coalescing pattern.
    solving: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

/// Hands memory freed by a solve back to the OS. A solve allocates ~100 MB
/// that glibc would otherwise keep mapped for reuse, so an idle function
/// stays at peak memory after its first solve. Borrowed from parasol.
fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: malloc_trim only releases free heap memory; it is thread-safe.
        unsafe {
            malloc_trim(0);
        }
    }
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

fn build_solver() -> Arc<dyn Solver> {
    let browser = build_browser();
    let ua = extract_user_agent_from_json(PROFILE_JSON).unwrap_or_default();
    Arc::new(CfsolveSolver {
        browser: Arc::new(browser),
        user_agent: ua,
    })
}

fn build_redis() -> Option<Arc<RedisSessionRegistry>> {
    let ttl = Duration::from_secs((DEFAULT_SESSION_TTL_MINUTES as u64) * 60);
    RedisSessionRegistry::from_env(ttl).map(Arc::new)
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
            // Per-session proxy: request.proxy takes precedence, else server default.
            // An empty proxy.url disables the proxy for this session.
            let proxy = if let Some(req_proxy) = &req.proxy {
                req_proxy.to_proxy_url()
            } else {
                state.config.proxy.clone()
            };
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

    let (mut proxy, existing_cookies) = if let Some(sid) = &req.session {
        let redis = state
            .redis
            .as_ref()
            .ok_or(ApiError::Internal("Redis not configured".into()))?;
        let session = redis.get(sid).await?;
        (session.proxy.clone(), session.cookies.clone())
    } else {
        (state.config.proxy.clone(), Vec::new())
    };

    // Per-request proxy overrides everything (FlareSolverr behavior).
    // An empty proxy.url disables the proxy for this request.
    if let Some(req_proxy) = &req.proxy {
        proxy = req_proxy.to_proxy_url();
    }

    let options = SolveOptions { proxy: proxy.clone() };
    let ua = state
        .solver
        .user_agent()
        .unwrap_or("cfsolve (native solver)")
        .to_string();

    let has_clearance = existing_cookies
        .iter()
        .any(|c| c.name == "cf_clearance" && !c.value.is_empty());

    tracing::info!(
        url = %req.url,
        proxy = ?proxy,
        has_clearance,
        "request.get dispatching"
    );

    if has_clearance {
        let fetch_result = state
            .solver
            .fetch_with_cookies(&req.url, &existing_cookies, &ua, &options)
            .await;
        if let Ok(result) = fetch_result
            && result.status != 403
            && result.status != 429
            && result.status != 503
        {
            // waitInSeconds on the cookie-replay fast path.
            if let Some(secs) = req.wait_in_seconds {
                if secs > 0 && secs <= 60 {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                }
            }
            let response = if req.return_only_cookies {
                String::new()
            } else {
                result.html
            };
            let solution = serde_json::json!({
                "url": result.url,
                "status": result.status,
                "response": response,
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

    let timeout_ms = req.effective_timeout_ms();

    // Per-host solve coalescing: acquire the host lock so concurrent requests
    // to the same host wait for one solve instead of each running their own.
    // After acquiring, re-check the cookie-replay fast path — another request
    // may have already solved this host while we waited for the lock.
    let host = req
        .url
        .splitn(4, '/')
        .nth(2)
        .unwrap_or_default()
        .to_owned();
    let host_lock = {
        let mut map = state.solving.lock().await;
        Arc::clone(map.entry(host.clone()).or_default())
    };
    let _guard = host_lock.lock().await;

    // Double-check: another request may have solved this host while we waited.
    if has_clearance {
        let fetch_result = state
            .solver
            .fetch_with_cookies(&req.url, &existing_cookies, &ua, &options)
            .await;
        if let Ok(result) = fetch_result
            && result.status != 403
            && result.status != 429
            && result.status != 503
        {
            if let Some(secs) = req.wait_in_seconds {
                if secs > 0 && secs <= 60 {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                }
            }
            let response = if req.return_only_cookies {
                String::new()
            } else {
                result.html
            };
            let solution = serde_json::json!({
                "url": result.url,
                "status": result.status,
                "response": response,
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

    tracing::info!(url = %req.url, host = %host, "solving challenge");
    let solve = state.solver.solve_url(&req.url, &options);
    let result = match tokio::time::timeout(Duration::from_millis(timeout_ms as u64), solve).await {
        Ok(inner) => inner.map_err(|e| {
            release_memory();
            let proxy_used = options.proxy.as_deref().unwrap_or("none");
            ApiError::Backend(flaresolverr_rs::error::BackendError::Network(format!(
                "cfsolve error: {e:#} | proxy: {proxy_used} | url: {}",
                req.url
            )))
        }),
        Err(_) => {
            release_memory();
            return Err(ApiError::Timeout);
        }
    };

    // Return freed heap to the OS after each solve.
    release_memory();

    let result = result?;
    if let Some(sid) = &req.session
        && let Some(redis) = &state.redis
    {
        redis.store_cookies(sid, result.cookies.clone()).await?;
    }

    // waitInSeconds: wait after solving before returning.
    if let Some(secs) = req.wait_in_seconds {
        if secs > 0 && secs <= 60 {
            tokio::time::sleep(Duration::from_secs(secs)).await;
        }
    }

    // returnOnlyCookies: strip the response body.
    let response = if req.return_only_cookies {
        String::new()
    } else {
        result.html
    };

    let solution = serde_json::json!({
        "url": result.url,
        "status": result.status,
        "response": response,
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
async fn main() -> Result<(), Error> {
    // Force the timezone to UTC. The Vercel serverless runtime (AWS Lambda)
    // has no /etc/localtime or /usr/share/zoneinfo, so iana_time_zone::get_timezone()
    // fails with "No such file or directory". Setting TZ=UTC makes the iana-time-zone
    // crate return "UTC" and makes libc's tzset() (used by chrono::Local) use UTC
    // without needing the zoneinfo database. This must run before any challenge
    // solving, which reads the host timezone in cfsolve's date_parsing_offsets probe.
    // SAFETY: this runs at the very start of main(), before any threads are spawned.
    if std::env::var("TZ").is_err() {
        unsafe { std::env::set_var("TZ", "UTC") };
    }

    // Initialize the tracing subscriber so tracing::info!/error! calls
    // actually emit to stderr (Vercel captures stderr as runtime logs).
    // Without this, all tracing macros are no-ops — vercel_runtime does
    // not install a subscriber for you, so every log line is silently
    // dropped and the Vercel dashboard shows nothing.
    use tracing_subscriber::EnvFilter;
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let solver = build_solver();
    let redis = build_redis();
    // Read PROXY from the environment. Config::default() hardcodes
    // `proxy: None` and never consults env vars — unlike the clap-based
    // CLI in src/main.rs, which reads `PROXY` via #[arg(env = "PROXY")].
    // Without this, a `PROXY=ss://...` set in Vercel is invisible to the
    // serverless handler, requests egress directly from Vercel's network,
    // and cfsolve fails with a network error.
    let mut config = Config {
        proxy: std::env::var("PROXY").ok().filter(|s| !s.is_empty()),
        ..Config::default()
    };

    // Resolve proxy: if PROXY is set to ss://..., start a local SOCKS5 proxy
    // that forwards through the shadowsocks server.
    let resolved_proxy = flaresolverr_rs::shadowsocks_proxy::resolve_proxy(&config.proxy)
        .await
        .map_err(|e| {
            vercel_runtime::Error::from(format!("failed to start shadowsocks proxy: {e}"))
        })?;
    if resolved_proxy != config.proxy {
        tracing::info!(
            original = ?config.proxy,
            resolved = ?resolved_proxy,
            "shadowsocks proxy resolved to local SOCKS5"
        );
        config.proxy = resolved_proxy;
    }

    // Set MALLOC_ARENA_MAX=1 to reduce glibc memory fragmentation. Each solve
    // allocates ~100 MB; without this, glibc creates one arena per thread and
    // keeps the memory mapped. Borrowed from parasol.
    // SAFETY: single-threaded at this point; the Tokio runtime is built afterwards.
    if std::env::var("MALLOC_ARENA_MAX").is_err() {
        unsafe { std::env::set_var("MALLOC_ARENA_MAX", "1") };
    }

    let state = HandlerState {
        solver,
        redis,
        config,
        solving: Arc::new(Mutex::new(HashMap::new())),
    };

    let router = Router::new()
        .route("/", axum::routing::get(service_info).post(v1_command))
        .route("/health", axum::routing::get(health))
        .route("/v1", axum::routing::post(v1_command))
        .with_state(state);

    let app = ServiceBuilder::new()
        .layer(VercelLayer::new())
        .service(router);

    vercel_runtime::run(app).await
}
