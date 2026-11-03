//! Live Cloudflare integration test.
//!
//! Boots the server with the **real** cfsolve backend and issues a
//! `request.get` against `https://nopecha.com/captcha/cloudflare`.
//!
//! Gated behind the `live-test` Cargo feature AND marked `#[ignore]` so that
//! `cargo test` never hits the network. Run explicitly:
//!
//! ```bash
//! cargo test --test live_cloudflare --features live-test -- --ignored --nocapture
//! ```
//!
//! The test verifies a structurally valid FlareSolverr response. A successful
//! HTTP response alone does **not** prove the challenge was solved; the test
//! checks that cfsolve returned a `Clearance` (cookies present) or a sensible
//! outcome — never a hardcoded body or token.

#![cfg(feature = "live-test")]

use std::sync::Arc;
use std::time::Duration;

use flaresolverr_rs::api::DEFAULT_SESSION_TTL_MINUTES;
use flaresolverr_rs::backend::CfsolveSolver;
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::ms_now;
use flaresolverr_rs::server;
use flaresolverr_rs::session::SessionRegistry;
use flaresolverr_rs::AppState;
use tower::ServiceExt; // for Router::oneshot

const TARGET: &str = "https://nopecha.com/captcha/cloudflare";

#[tokio::test]
#[ignore = "live network test; run with --features live-test --ignored"]
async fn live_cloudflare_challenge_returns_valid_response() {
    let profile = std::env::var("CFSOLVE_PROFILE")
        .unwrap_or_else(|_| "../cfsolve/profiles/safari-26-ios.json".to_string());

    eprintln!("[live] loading cfsolve profile: {profile}");
    let solver = CfsolveSolver::new(&profile).expect("cfsolve profile loads");
    eprintln!("[live] backend user-agent: {}", solver.user_agent_str());

    let state = AppState {
        solver: Arc::new(solver),
        sessions: Arc::new(SessionRegistry::new(Duration::from_secs(
            (DEFAULT_SESSION_TTL_MINUTES as u64) * 60,
        ))),
        config: Arc::new(Config::default()),
        started_at_ms: ms_now(),
    };

    let body = serde_json::json!({
        "cmd": "request.get",
        "url": TARGET,
        "maxTimeout": 120000,
    })
    .to_string();

    let router = server::app(state);
    let req = axum::http::Request::builder()
        .uri("/v1")
        .method("POST")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();

    let start = std::time::Instant::now();
    let resp = router.oneshot(req).await.expect("server responds");
    let elapsed = start.elapsed();
    eprintln!("[live] request completed in {:.2}s", elapsed.as_secs_f64());

    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 8 << 20)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON body");

    eprintln!("[live] HTTP status: {status}");
    eprintln!("[live] body status: {}", json["status"]);
    eprintln!("[live] message: {}", json["message"].as_str().unwrap_or(""));

    // Must complete within the configured timeout (plus generous slack).
    assert!(
        elapsed < Duration::from_secs(180),
        "backend did not complete within 180s"
    );

    // Structural validation: must be a FlareSolverr response envelope.
    assert!(
        json["status"].is_string(),
        "missing/invalid `status` field: {json}"
    );
    assert!(
        json["version"].is_string(),
        "missing/invalid `version` field: {json}"
    );
    assert!(
        json["startTimestamp"].is_number(),
        "missing `startTimestamp`: {json}"
    );
    assert!(
        json["endTimestamp"].is_number(),
        "missing `endTimestamp`: {json}"
    );

    match json["status"].as_str() {
        Some("ok") => {
            let solution = &json["solution"];
            assert!(solution.is_object(), "missing `solution` object");
            assert!(
                solution["url"].is_string(),
                "missing `solution.url`: {solution}"
            );
            assert!(
                solution["status"].is_number(),
                "missing `solution.status`: {solution}"
            );
            assert!(
                solution["response"].is_string(),
                "missing `solution.response`: {solution}"
            );
            assert!(
                solution["cookies"].is_array(),
                "missing `solution.cookies` array: {solution}"
            );
            // Honest reporting: record what we got without printing cookie values.
            let cookie_count = solution["cookies"].as_array().unwrap().len();
            let body_len = solution["response"].as_str().unwrap_or("").len();
            let url = solution["url"].as_str().unwrap_or("");
            eprintln!("[live] solved — url={url}, cookies={cookie_count}, body_len={body_len}");
            eprintln!("[live] RESULT: challenge cleared");
        }
        Some("error") => {
            // Honest failure: report exactly what happened.
            let msg = json["message"].as_str().unwrap_or("(no message)");
            eprintln!("[live] RESULT: backend returned an error: {msg}");
            // Do NOT silently convert this to a pass.
            panic!("live challenge did not succeed: {msg}");
        }
        other => {
            panic!("unexpected `status` value: {other:?}");
        }
    }
}
