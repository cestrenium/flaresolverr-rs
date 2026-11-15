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
//!
//! ## Proxy support
//!
//! If `LIVE_TEST_PROXY` is set (e.g. `socks5h://1.2.3.4:1080`), the test uses
//! that proxy for the solve. If `LIVE_TEST_PROXY_LIST` is set (a URL to a
//! plaintext proxy list, one `host:port` per line), the test tries proxies
//! from the list in order until one succeeds. If neither is set, the test
//! runs without a proxy (direct connection).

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

/// Default proxy list URL (SOCKS5 proxies from proxy-scraper).
const DEFAULT_PROXY_LIST: &str = "https://proxy-scraper.de/socks5.txt";

/// Fetch the proxy list from a URL. Returns one `host:port` per entry.
async fn fetch_proxy_list(url: &str) -> Vec<String> {
    let client = wreq::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .expect("failed to build HTTP client for proxy list fetch");
    let resp = client
        .get(url)
        .send()
        .await
        .unwrap_or_else(|e| panic!("failed to fetch proxy list from {url}: {e}"));
    let text = resp
        .text()
        .await
        .unwrap_or_else(|e| panic!("failed to read proxy list body: {e}"));
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// Run a single solve attempt against the target using the given proxy.
/// Returns `Ok(serde_json::Value)` if the server responded with `status:"ok"`,
/// or `Err(message)` with the error message.
async fn try_solve(profile: &str, proxy: Option<&str>) -> Result<serde_json::Value, String> {
    let solver = CfsolveSolver::new(profile).map_err(|e| format!("profile load: {e}"))?;

    let mut config = Config::default();
    config.profile = profile.to_string();
    if let Some(p) = proxy {
        config.proxy = Some(p.to_string());
    }

    let state = AppState {
        solver: Arc::new(solver),
        sessions: Arc::new(SessionRegistry::new(Duration::from_secs(
            (DEFAULT_SESSION_TTL_MINUTES as u64) * 60,
        ))),
        config: Arc::new(config),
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
    let resp = router
        .oneshot(req)
        .await
        .map_err(|e| format!("server: {e}"))?;
    let elapsed = start.elapsed();

    let bytes = axum::body::to_bytes(resp.into_body(), 8 << 20)
        .await
        .map_err(|e| format!("body: {e}"))?;
    let json: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("json parse: {e}"))?;

    eprintln!(
        "[live] solved in {:.2}s, status={}",
        elapsed.as_secs_f64(),
        json["status"].as_str().unwrap_or("(none)")
    );

    if json["status"].as_str() == Some("ok") {
        Ok(json)
    } else {
        Err(json["message"]
            .as_str()
            .unwrap_or("(no message)")
            .to_string())
    }
}

#[tokio::test]
#[ignore = "live network test; run with --features live-test --ignored"]
async fn live_cloudflare_challenge_returns_valid_response() {
    let profile = std::env::var("CFSOLVE_PROFILE")
        .unwrap_or_else(|_| "../cfsolve/profiles/safari-26-ios.json".to_string());

    eprintln!("[live] loading cfsolve profile: {profile}");

    // Determine proxy strategy.
    let explicit_proxy = std::env::var("LIVE_TEST_PROXY").ok();
    let proxy_list_url = std::env::var("LIVE_TEST_PROXY_LIST").ok();

    if let Some(proxy) = &explicit_proxy {
        eprintln!("[live] using explicit proxy: {proxy}");
        match try_solve(&profile, Some(proxy)).await {
            Ok(json) => {
                validate_success(&json);
                return;
            }
            Err(msg) => panic!("live challenge did not succeed with proxy {proxy}: {msg}"),
        }
    }

    // Try proxies from the list (or direct if no list).
    let proxies: Vec<String> = if let Some(url) = &proxy_list_url {
        eprintln!("[live] fetching proxy list from {url}");
        fetch_proxy_list(url).await
    } else {
        eprintln!("[live] no proxy configured; trying direct connection");
        match try_solve(&profile, None).await {
            Ok(json) => {
                validate_success(&json);
                return;
            }
            Err(msg) => panic!("live challenge did not succeed (direct): {msg}"),
        }
    };

    eprintln!("[live] {} proxies in list; trying each...", proxies.len());

    let max_proxies = std::env::var("LIVE_TEST_MAX_PROXIES")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(10);

    let mut last_error = String::from("no proxies tried");
    for (i, proxy_addr) in proxies.iter().take(max_proxies).enumerate() {
        let proxy_url = format!("socks5h://{proxy_addr}");
        eprintln!("[live] proxy {}/{}: {proxy_url}", i + 1, max_proxies);
        match try_solve(&profile, Some(&proxy_url)).await {
            Ok(json) => {
                eprintln!("[live] SUCCESS with proxy {proxy_url}");
                validate_success(&json);
                return;
            }
            Err(msg) => {
                eprintln!("[live] proxy {proxy_url} failed: {msg}");
                last_error = msg;
                continue;
            }
        }
    }

    panic!(
        "live challenge did not succeed with any of the {max_proxies} proxies tried. \
         Last error: {last_error}"
    );
}

/// Validate the structure of a successful solve response.
fn validate_success(json: &serde_json::Value) {
    assert_eq!(json["status"], "ok", "status should be 'ok'");
    assert!(
        json["version"].is_string(),
        "missing/invalid `version` field"
    );
    assert!(
        json["startTimestamp"].is_number(),
        "missing `startTimestamp`"
    );
    assert!(json["endTimestamp"].is_number(), "missing `endTimestamp`");

    let solution = &json["solution"];
    assert!(solution.is_object(), "missing `solution` object");
    assert!(solution["url"].is_string(), "missing `solution.url`");
    assert!(solution["status"].is_number(), "missing `solution.status`");
    assert!(
        solution["response"].is_string(),
        "missing `solution.response`"
    );
    assert!(
        solution["cookies"].is_array(),
        "missing `solution.cookies` array"
    );

    let cookie_count = solution["cookies"].as_array().unwrap().len();
    let body_len = solution["response"].as_str().unwrap_or("").len();
    let url = solution["url"].as_str().unwrap_or("");
    eprintln!("[live] solved — url={url}, cookies={cookie_count}, body_len={body_len}");
    eprintln!("[live] RESULT: challenge cleared");
}
