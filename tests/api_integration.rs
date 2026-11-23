//! Local API integration tests.
//!
//! These tests spin up the HTTP server against a **mock backend** (no network,
//! no cfsolve) and exercise all endpoints deterministically. They run on every
//! CI execution.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use flaresolverr_rs::AppState;
use flaresolverr_rs::api::{Cookie, DEFAULT_SESSION_TTL_MINUTES};
use flaresolverr_rs::backend::{FetchResult, SolveOptions, SolveResult, Solver};
use flaresolverr_rs::config::Config;
use flaresolverr_rs::error::{BackendError, ms_now};
use flaresolverr_rs::server;
use flaresolverr_rs::session::SessionRegistry;
use tower::ServiceExt; // for Router::oneshot

/// A mock solver that returns a canned successful solve.
struct OkSolver;
#[async_trait]
impl Solver for OkSolver {
    async fn solve_url(&self, _url: &str, _o: &SolveOptions) -> Result<SolveResult, BackendError> {
        Ok(SolveResult {
            url: "https://example.com/".to_string(),
            status: 200,
            html: "<html><title>Example</title></html>".to_string(),
            cookies: vec![Cookie {
                name: "cf_clearance".to_string(),
                value: "MOCK_TOKEN".to_string(),
                domain: ".example.com".to_string(),
                path: "/".to_string(),
                expires: Some(999.0),
                size: Some(12),
                http_only: true,
                secure: true,
                session: Some(false),
                same_site: "None".to_string(),
            }],
            user_agent: "mock-ua".to_string(),
            turnstile_token: None,
        })
    }

    async fn fetch_with_cookies(
        &self,
        _url: &str,
        _cookies: &[Cookie],
        _ua: &str,
        _o: &SolveOptions,
    ) -> Result<FetchResult, BackendError> {
        // Always return a challenge page so tests fall back to solve_url.
        Err(BackendError::NotChallenged)
    }

    fn user_agent(&self) -> Option<&str> {
        Some("mock-ua")
    }
}

/// A mock solver that always fails (simulates a backend error).
struct FailSolver;
#[async_trait]
impl Solver for FailSolver {
    async fn solve_url(&self, _url: &str, _o: &SolveOptions) -> Result<SolveResult, BackendError> {
        Err(BackendError::Network("mock failure".to_string()))
    }

    async fn fetch_with_cookies(
        &self,
        _url: &str,
        _cookies: &[Cookie],
        _ua: &str,
        _o: &SolveOptions,
    ) -> Result<FetchResult, BackendError> {
        Err(BackendError::Network("mock failure".to_string()))
    }
}

fn state_with(solver: Arc<dyn Solver>) -> AppState {
    AppState {
        solver,
        sessions: Arc::new(SessionRegistry::new(Duration::from_secs(
            (DEFAULT_SESSION_TTL_MINUTES as u64) * 60,
        ))),
        config: Arc::new(Config::default()),
        started_at_ms: ms_now(),
    }
}

fn ok_state() -> AppState {
    state_with(Arc::new(OkSolver))
}

async fn post_v1(state: AppState, body: &str) -> (axum::http::StatusCode, serde_json::Value) {
    let router = server::app(state);
    let req = axum::http::Request::builder()
        .uri("/v1")
        .method("POST")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

async fn get(state: AppState, uri: &str) -> (axum::http::StatusCode, serde_json::Value) {
    let router = server::app(state);
    let req = axum::http::Request::builder()
        .uri(uri)
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn get_root_returns_service_info() {
    let (status, json) = get(ok_state(), "/").await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["msg"], "FlareSolverr is ready!");
    assert_eq!(json["version"], flaresolverr_rs::VERSION);
    assert_eq!(json["userAgent"], "mock-ua");
}

#[tokio::test]
async fn get_health_reports_ok() {
    let (status, json) = get(ok_state(), "/health").await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(json["version"], flaresolverr_rs::VERSION);
    assert!(json["startTimestamp"].is_number());
    assert!(json["endTimestamp"].is_number());
}

#[tokio::test]
async fn post_v1_request_get_success() {
    let body = r#"{"cmd":"request.get","url":"https://example.com/","maxTimeout":30000}"#;
    let (status, json) = post_v1(ok_state(), body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(json["message"], "Challenge solved successfully");
    assert_eq!(json["solution"]["status"], 200);
    assert_eq!(json["solution"]["url"], "https://example.com/");
    assert!(
        json["solution"]["response"]
            .as_str()
            .unwrap()
            .contains("Example")
    );
    assert_eq!(json["solution"]["cookies"][0]["name"], "cf_clearance");
}

#[tokio::test]
async fn post_v1_request_post_success() {
    let body =
        r#"{"cmd":"request.post","url":"https://example.com/login","postData":"user=test&pass=x"}"#;
    let (status, json) = post_v1(ok_state(), body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "ok");
}

#[tokio::test]
async fn post_v1_invalid_json_handled() {
    let (status, json) = post_v1(ok_state(), "{not json").await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(json["message"].as_str().unwrap().contains("Invalid JSON"));
}

#[tokio::test]
async fn post_v1_missing_cmd_handled() {
    let (status, json) = post_v1(ok_state(), r#"{"url":"https://x.com/"}"#).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("cmd is required")
    );
}

#[tokio::test]
async fn post_v1_unknown_command_rejected() {
    let (status, json) = post_v1(ok_state(), r#"{"cmd":"bogus"}"#).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("Unknown command")
    );
}

#[tokio::test]
async fn post_v1_missing_url_rejected() {
    let (status, json) = post_v1(ok_state(), r#"{"cmd":"request.get"}"#).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("url is required")
    );
}

#[tokio::test]
async fn post_v1_request_post_missing_postdata_rejected() {
    let (status, json) = post_v1(
        ok_state(),
        r#"{"cmd":"request.post","url":"https://x.com/"}"#,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(json["message"].as_str().unwrap().contains("postData"));
}

#[tokio::test]
async fn post_v1_wrong_content_type_rejected() {
    let router = server::app(ok_state());
    let req = axum::http::Request::builder()
        .uri("/v1")
        .method("POST")
        .header("content-type", "text/plain")
        .body(axum::body::Body::from(r#"{"cmd":"sessions.list"}"#))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
}

#[tokio::test]
async fn sessions_create_auto_generates_id() {
    let body = r#"{"cmd":"sessions.create"}"#;
    let (status, json) = post_v1(ok_state(), body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "ok");
    let sessions = json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert!(!sessions[0].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn sessions_create_duplicate_is_idempotent() {
    let state = ok_state();
    let body = r#"{"cmd":"sessions.create","session":"dup-id"}"#;
    let (s1, j1) = post_v1(state.clone(), body).await;
    assert_eq!(s1, axum::http::StatusCode::OK);
    assert_eq!(j1["status"], "ok");
    let (s2, j2) = post_v1(state, body).await;
    assert_eq!(s2, axum::http::StatusCode::OK);
    assert_eq!(j2["status"], "ok");
    assert_eq!(j2["message"], "Session already exists.");
}

#[tokio::test]
async fn sessions_list_and_destroy() {
    let state = ok_state();
    post_v1(state.clone(), r#"{"cmd":"sessions.create","session":"s1"}"#).await;
    post_v1(state.clone(), r#"{"cmd":"sessions.create","session":"s2"}"#).await;
    let (_, j) = post_v1(state.clone(), r#"{"cmd":"sessions.list"}"#).await;
    let mut ids = j["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, vec!["s1".to_string(), "s2".to_string()]);

    let (_, j) = post_v1(
        state.clone(),
        r#"{"cmd":"sessions.destroy","session":"s1"}"#,
    )
    .await;
    assert_eq!(j["status"], "ok");
    let (_, j) = post_v1(state, r#"{"cmd":"sessions.list"}"#).await;
    assert_eq!(j["sessions"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn sessions_destroy_unknown_rejected() {
    let (_, j) = post_v1(
        ok_state(),
        r#"{"cmd":"sessions.destroy","session":"ghost"}"#,
    )
    .await;
    assert_eq!(j["status"], "error");
    assert!(j["message"].as_str().unwrap().contains("not found"));
}

#[tokio::test]
async fn backend_failure_does_not_crash_server() {
    let state = state_with(Arc::new(FailSolver));
    let body = r#"{"cmd":"request.get","url":"https://example.com/"}"#;
    let (status, json) = post_v1(state, body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "error");
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("Unable to connect to target")
    );
}

#[tokio::test]
async fn legacy_root_post_works() {
    let router = server::app(ok_state());
    let req = axum::http::Request::builder()
        .uri("/")
        .method("POST")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"cmd":"sessions.list"}"#.to_string(),
        ))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), axum::http::StatusCode::OK);
}

#[tokio::test]
async fn request_with_session_stores_cookies() {
    let state = ok_state();
    // Create a session.
    post_v1(state.clone(), r#"{"cmd":"sessions.create","session":"sx"}"#).await;
    // Use it for a request.
    let body = r#"{"cmd":"request.get","url":"https://example.com/","session":"sx"}"#;
    let (status, json) = post_v1(state.clone(), body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(json["solution"]["cookies"][0]["name"], "cf_clearance");
}
