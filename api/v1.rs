//! Vercel serverless function: POST /v1
//!
//! Handles FlareSolverr-compatible command requests. The cfsolve profile is
//! embedded at compile time; sessions are stored in Upstash Redis.

use std::sync::Arc;
use std::time::Duration;

use http_body_util::BodyExt;
use serde_json::Value;
use vercel_runtime::{run, Body, Error, Request, Response, StatusCode};

use flaresolverr_rs::api::{ok_response, Request as FsRequest, DEFAULT_SESSION_TTL_MINUTES};
use flaresolverr_rs::backend::{extract_user_agent_from_json, CfsolveSolver, SolveOptions, Solver};
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::{ApiError, ms_now};
use flaresolverr_rs::session_redis::RedisSessionRegistry;
use flaresolverr_rs::VERSION;

/// Embed the cfsolve profile and answer files at compile time.
const PROFILE_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios.json");
const ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/answers.json");
const CHALLENGE_PAGE_ANSWERS_JSON: &str =
    include_str!("../cfsolve/profiles/safari-26-ios/challenge-page-answers.json");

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

/// Check Bearer token auth. Returns true if authorized.
fn check_auth(req: &Request) -> bool {
    let expected = std::env::var("FLARESOLVERR_AUTH_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());

    match expected {
        None => true, // Auth disabled
        Some(token) => {
            let auth_header = req
                .headers()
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

/// Build the solver from the embedded profile.
fn build_solver() -> Arc<dyn Solver> {
    let browser = build_browser();
    let ua = extract_user_agent_from_json(PROFILE_JSON).unwrap_or_default();
    Arc::new(CfsolveSolver {
        browser: Arc::new(browser),
        user_agent: ua,
    })
}

/// Build Redis session registry from env.
fn build_redis() -> Option<Arc<RedisSessionRegistry>> {
    let ttl = Duration::from_secs((DEFAULT_SESSION_TTL_MINUTES as u64) * 60);
    RedisSessionRegistry::from_env(ttl).map(Arc::new)
}

/// Handle the FlareSolverr command.
async fn handle_command(
    req: &FsRequest,
    solver: &Arc<dyn Solver>,
    redis: &Option<Arc<RedisSessionRegistry>>,
    config: &Config,
) -> Result<Value, ApiError> {
    let start_ms = ms_now();
    let cmd = req.cmd.as_str();

    match cmd {
        "request.get" | "request.post" => {
            handle_request(req, solver, redis, config, start_ms).await
        }
        "sessions.create" => {
            let proxy = config.proxy.clone();
            let redis = redis.as_ref().ok_or(ApiError::Internal(
                "Redis not configured".into(),
            ))?;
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
            let redis = redis.as_ref().ok_or(ApiError::Internal(
                "Redis not configured".into(),
            ))?;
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
            let redis = redis.as_ref().ok_or(ApiError::Internal(
                "Redis not configured".into(),
            ))?;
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

/// Handle request.get / request.post.
async fn handle_request(
    req: &FsRequest,
    solver: &Arc<dyn Solver>,
    redis: &Option<Arc<RedisSessionRegistry>>,
    config: &Config,
    start_ms: i64,
) -> Result<Value, ApiError> {
    // Validate
    req.validate()?;

    let (proxy, existing_cookies) = if let Some(sid) = &req.session {
        let redis = redis.as_ref().ok_or(ApiError::Internal(
            "Redis not configured".into(),
        ))?;
        let session = redis.get(sid).await?;
        (session.proxy.clone(), session.cookies.clone())
    } else {
        (config.proxy.clone(), Vec::new())
    };

    let options = SolveOptions { proxy };
    let ua = solver
        .user_agent()
        .unwrap_or("cfsolve (native solver)")
        .to_string();

    // Cookie-replay fast path
    let has_clearance = existing_cookies
        .iter()
        .any(|c| c.name == "cf_clearance" && !c.value.is_empty());

    if has_clearance {
        let fetch_result = solver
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

    // Full solve
    let timeout_ms = req.effective_timeout_ms();
    let solve = solver.solve_url(&req.url, &options);
    let result = match tokio::time::timeout(
        Duration::from_millis(timeout_ms as u64),
        solve,
    )
    .await
    {
        Ok(inner) => inner.map_err(ApiError::Backend),
        Err(_) => return Err(ApiError::Timeout),
    };

    let result = result?;
    if let Some(sid) = &req.session {
        if let Some(redis) = redis {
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

#[tokio::main]
async fn main() -> Result<(), Error> {
    run(handler).await
}

pub async fn handler(req: Request) -> Result<Response<Body>, Error> {
    // Auth check (reads headers before consuming body)
    if !check_auth(&req) {
        let body = serde_json::json!({
            "status": "error",
            "message": "Unauthorized: invalid or missing Bearer token",
            "version": VERSION,
        });
        return Ok(Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header("Content-Type", "application/json")
            .body(body.to_string().into())?);
    }

    // Parse the request body as FlareSolverr JSON
    let (_, body) = req.into_parts();
    let body_bytes = body.collect().await?.to_bytes();
    let fs_req: FsRequest = match serde_json::from_slice(&body_bytes) {
        Ok(r) => r,
        Err(e) => {
            let err = ApiError::InvalidJson(e.to_string());
            return Ok(error_response(&err));
        }
    };

    // Validate
    if let Err(e) = fs_req.validate() {
        return Ok(error_response(&e));
    }

    // Build services (cold-start initialization)
    let solver = build_solver();
    let redis = build_redis();
    let config = Config::default();

    // Dispatch
    match handle_command(&fs_req, &solver, &redis, &config).await {
        Ok(json) => Ok(Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/json")
            .body(json.to_string().into())?),
        Err(e) => Ok(error_response(&e)),
    }
}

fn error_response(err: &ApiError) -> Response<Body> {
    let now = ms_now();
    let body = serde_json::json!({
        "status": "error",
        "message": err.message(),
        "startTimestamp": now,
        "endTimestamp": now,
        "version": VERSION,
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .body(body.to_string().into())
        .unwrap()
}
