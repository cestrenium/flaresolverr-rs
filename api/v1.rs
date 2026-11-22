//! Vercel serverless function entry point for POST /v1.
//!
//! This file is the Vercel handler. It uses the `vercel_runtime` crate to
//! adapt an axum app to Vercel's serverless function model.
//!
//! The profile is embedded at compile time via `include_str!` so there's no
//! filesystem dependency at runtime. Sessions are stored in Upstash Redis
//! (via REST API) so they persist across invocations.

use std::sync::Arc;
use std::time::Duration;

use flaresolverr_rs::api::DEFAULT_SESSION_TTL_MINUTES;
use flaresolverr_rs::backend::{CfsolveSolver, Solver};
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::ms_now;
use flaresolverr_rs::session_redis::RedisSessionRegistry;
use flaresolverr_rs::ServerlessState;

/// Embed the cfsolve profile and answer files at compile time.
/// Paths are relative to this file's location (api/v1.rs).
const PROFILE_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios.json");
const ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/answers.json");
const CHALLENGE_PAGE_ANSWERS_JSON: &str =
    include_str!("../cfsolve/profiles/safari-26-ios/challenge-page-answers.json");

/// Build a cfsolve Browser from embedded profile data (no filesystem IO).
fn build_embedded_browser() -> Result<cfsolve::Browser, cfsolve::Error> {
    let fingerprint: serde_json::Value =
        serde_json::from_str(PROFILE_JSON).expect("embedded profile is valid JSON");

    let answers: cfsolve::Answers =
        serde_json::from_str(ANSWERS_JSON).expect("embedded answers are valid JSON");

    let challenge_page_answers: cfsolve::Answers =
        serde_json::from_str(CHALLENGE_PAGE_ANSWERS_JSON)
            .expect("embedded challenge-page answers are valid JSON");

    cfsolve::Browser::try_new(fingerprint, Some(answers), Some(challenge_page_answers))
}

/// Build the solver from the embedded profile.
fn build_solver() -> Arc<dyn Solver> {
    let browser = build_embedded_browser().expect("failed to build embedded cfsolve Browser");
    Arc::new(CfsolveSolver {
        browser: Arc::new(browser),
        user_agent: flaresolverr_rs::backend::extract_user_agent_from_json(PROFILE_JSON),
    })
}

// TODO: When vercel_runtime crate is available, implement the handler here.
// For now, this is a placeholder that documents the intended architecture.
// The actual Vercel handler will use:
//   #[tokio::main]
//   async fn handler(req: Request) -> Response { ... }
// with the vercel_runtime crate.
//
// The handler will:
// 1. Build (or reuse) the embedded cfsolve Browser (OnceLock)
// 2. Connect to Upstash Redis for sessions
// 3. Parse the FlareSolverr request
// 4. Dispatch to handle_command (or a serverless variant)
// 5. Return the JSON response

/// Placeholder handler — will be replaced with vercel_runtime handler.
pub async fn handle_v1_request(
    body: serde_json::Value,
    state: &ServerlessState,
) -> serde_json::Value {
    // This is a stub. The actual implementation will parse the FlareSolverr
    // request from `body`, dispatch to the appropriate command handler,
    // and return the response.
    serde_json::json!({
        "status": "error",
        "message": "Serverless handler not yet implemented. Use the binary deployment for now.",
        "version": flaresolverr_rs::VERSION,
    })
}

/// Build the serverless state (called once per cold start).
pub fn build_serverless_state() -> ServerlessState {
    let solver = build_solver();
    let redis_sessions = Arc::new(
        RedisSessionRegistry::from_env(Duration::from_secs(
            (DEFAULT_SESSION_TTL_MINUTES as u64) * 60,
        ))
        .expect("UPSTASH_REDIS_REST_URL and UPSTASH_REDIS_REST_TOKEN must be set"),
    );
    let config = Config::default();
    ServerlessState {
        solver,
        redis_sessions,
        config: Arc::new(config),
        started_at_ms: ms_now(),
    }
}
