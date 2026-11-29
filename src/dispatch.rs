//! Command dispatch: take a validated `Request` + `AppState` and produce a
//! FlareSolverr-compatible `Response`.

use std::time::Duration;

use crate::AppState;
use crate::api::{Request, Response, Solution, ok_response};
use crate::backend::{FetchResult, SolveOptions, SolveResult};
use crate::error::ApiError;

/// Handle a validated request, producing a success response or an `ApiError`.
pub async fn handle_command(req: &Request, state: &AppState) -> Result<Response, ApiError> {
    let start_ms = crate::error::ms_now();
    match req.cmd.as_str() {
        "request.get" | "request.post" => handle_request(req, state, start_ms).await,
        "sessions.create" => handle_session_create(req, state, start_ms),
        "sessions.list" => handle_session_list(state, start_ms),
        "sessions.destroy" => handle_session_destroy(req, state, start_ms),
        other => Err(ApiError::UnknownCommand(other.to_string())),
    }
}

/// Detect whether an HTTP response is a Cloudflare challenge page.
///
/// Challenge pages typically return status 403 or 503 and contain markers like
/// `Just a moment`, `cf-challenge`, `challenge-platform`, or
/// `__cf_chl_f_tk` in the HTML.
fn is_challenge_page(status: i32, html: &str) -> bool {
    if !matches!(status, 403 | 429 | 503) {
        return false;
    }
    html.contains("Just a moment")
        || html.contains("cf-challenge")
        || html.contains("challenge-platform")
        || html.contains("__cf_chl_f_tk")
        || html.contains("cf_chl_opt")
        || html.contains("/cdn-cgi/challenge-platform/")
}

/// `request.get` / `request.post`.
async fn handle_request(
    req: &Request,
    state: &AppState,
    start_ms: i64,
) -> Result<Response, ApiError> {
    // Resolve the proxy: per-request proxy takes precedence, then session
    // proxy, then the server default. Matches FlareSolverr's precedence:
    // request.proxy > session.proxy > server PROXY_URL.
    let (mut proxy, existing_cookies) = if let Some(sid) = &req.session {
        match state.sessions.get(sid) {
            Ok(entry) => (entry.proxy.clone(), entry.cookies.clone()),
            Err(_) => return Err(ApiError::SessionNotFound),
        }
    } else {
        (state.config.proxy.clone(), Vec::new())
    };

    // Per-request proxy overrides everything (FlareSolverr behavior).
    // An empty proxy.url disables the proxy for this request.
    if let Some(req_proxy) = &req.proxy {
        proxy = req_proxy.to_proxy_url();
    }

    let options = SolveOptions { proxy };
    let ua = state
        .solver
        .user_agent()
        .unwrap_or("cfsolve (native solver)")
        .to_string();

    // Cookie-replay fast path: if the session has a cf_clearance cookie, try
    // fetching the page directly first. If it's not a challenge, return it
    // immediately (fast). If it IS a challenge, fall back to solve_url.
    let has_clearance = existing_cookies
        .iter()
        .any(|c| c.name == "cf_clearance" && !c.value.is_empty());

    if has_clearance {
        tracing::debug!(
            "session has cf_clearance; trying cookie-replay fast path for {}",
            req.url
        );
        let fetch_result = state
            .solver
            .fetch_with_cookies(&req.url, &existing_cookies, &ua, &options)
            .await;

        match fetch_result {
            Ok(FetchResult { url, status, html }) => {
                if !is_challenge_page(status, &html) {
                    tracing::debug!(
                        "cookie-replay succeeded (status {}); returning without re-solving",
                        status
                    );

                    // waitInSeconds on the cookie-replay fast path too.
                    if let Some(secs) = req.wait_in_seconds {
                        if secs > 0 && secs <= 60 {
                            tokio::time::sleep(Duration::from_secs(secs)).await;
                        }
                    }

                    let response = if req.return_only_cookies {
                        String::new()
                    } else {
                        html
                    };

                    let solution = Solution {
                        url,
                        status,
                        response,
                        cookies: existing_cookies.clone(),
                        user_agent: ua,
                        turnstile_token: None,
                    };
                    return Ok(ok_response(
                        "Challenge solved successfully",
                        start_ms,
                        Some(solution),
                        None,
                    ));
                }
                tracing::debug!(
                    "cookie-replay returned a challenge page (status {}); falling back to solve",
                    status
                );
            }
            Err(e) => {
                tracing::debug!("cookie-replay fetch failed ({}); falling back to solve", e);
            }
        }
    }

    let timeout_ms = req.effective_timeout_ms();
    let solve = state.solver.solve_url(&req.url, &options);

    let result = match tokio::time::timeout(Duration::from_millis(timeout_ms as u64), solve).await {
        Ok(inner) => inner.map_err(ApiError::Backend),
        Err(_) => return Err(ApiError::Timeout),
    };

    let SolveResult {
        url,
        status,
        html,
        cookies,
        user_agent,
        turnstile_token,
    } = result?;

    // Store cookies into the session (if one was used).
    if let Some(sid) = &req.session {
        state.sessions.store_cookies(sid, cookies.clone());
    }

    // waitInSeconds: wait after solving before returning, to allow dynamic
    // content to load. (cfsolve fetches the final page, so this is a simple
    // sleep — no browser is involved.)
    if let Some(secs) = req.wait_in_seconds {
        if secs > 0 && secs <= 60 {
            tokio::time::sleep(Duration::from_secs(secs)).await;
        }
    }

    // returnOnlyCookies: strip the response body, leaving only cookies.
    let response = if req.return_only_cookies {
        String::new()
    } else {
        html
    };

    let solution = Solution {
        url,
        status,
        response,
        cookies,
        user_agent,
        turnstile_token,
    };

    Ok(ok_response(
        "Challenge solved successfully",
        start_ms,
        Some(solution),
        None,
    ))
}

/// `sessions.create`.
fn handle_session_create(
    req: &Request,
    state: &AppState,
    start_ms: i64,
) -> Result<Response, ApiError> {
    // Per-session proxy: request.proxy takes precedence, else server default.
    // An empty proxy.url disables the proxy for this session.
    let proxy = if let Some(req_proxy) = &req.proxy {
        req_proxy.to_proxy_url()
    } else {
        state.config.proxy.clone()
    };
    let id = match state
        .sessions
        .create(req.session.clone(), req.session_ttl_minutes, proxy)
    {
        Ok(id) => id,
        Err(ApiError::SessionAlreadyExists) => {
            // Idempotent: FlareSolverr returns status:"ok".
            let id = req.session.clone().unwrap_or_default();
            return Ok(ok_response(
                "Session already exists.",
                start_ms,
                None,
                Some(vec![id]),
            ));
        }
        Err(e) => return Err(e),
    };
    Ok(ok_response(
        "Session created successfully",
        start_ms,
        None,
        Some(vec![id]),
    ))
}

/// `sessions.list`.
fn handle_session_list(state: &AppState, start_ms: i64) -> Result<Response, ApiError> {
    let ids = state.sessions.list();
    Ok(ok_response(
        "Session list retrieved",
        start_ms,
        None,
        Some(ids),
    ))
}

/// `sessions.destroy`.
fn handle_session_destroy(
    req: &Request,
    state: &AppState,
    start_ms: i64,
) -> Result<Response, ApiError> {
    let id = req
        .session
        .as_deref()
        .ok_or(ApiError::MissingField("session"))?;
    state.sessions.destroy(id)?;
    Ok(ok_response(
        "Session destroyed successfully",
        start_ms,
        None,
        None,
    ))
}

// ---------------------------------------------------------------------------
// Tests (using a mock solver)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crate::api::Cookie;
    use crate::backend::{FetchResult, SolveOptions, Solver};
    use crate::config::Config;
    use crate::error::BackendError;
    use crate::session::SessionRegistry;
    use async_trait::async_trait;
    use std::time::Duration;

    /// Inline mock solver for unit tests.
    struct MockSolver {
        result: Result<SolveResult, BackendError>,
    }

    #[async_trait]
    impl Solver for MockSolver {
        async fn solve_url(
            &self,
            _url: &str,
            _options: &SolveOptions,
        ) -> Result<SolveResult, BackendError> {
            self.result.clone()
        }

        async fn fetch_with_cookies(
            &self,
            _url: &str,
            _cookies: &[Cookie],
            _user_agent: &str,
            _options: &SolveOptions,
        ) -> Result<FetchResult, BackendError> {
            // Mock: always signal that a challenge is present so tests fall
            // back to solve_url (the mock doesn't test the fast path).
            Err(BackendError::NotChallenged)
        }
    }

    fn mock_state(result: Result<SolveResult, BackendError>) -> AppState {
        let solver: Arc<dyn Solver> = Arc::new(MockSolver { result });
        AppState {
            solver,
            sessions: Arc::new(SessionRegistry::new(Duration::from_secs(30 * 60))),
            config: Arc::new(Config::default()),
            started_at_ms: 0,
        }
    }

    fn ok_solve_result() -> SolveResult {
        SolveResult {
            url: "https://example.com/".to_string(),
            status: 200,
            html: "<html>ok</html>".to_string(),
            cookies: vec![Cookie {
                name: "cf_clearance".into(),
                value: "TKN".into(),
                domain: ".example.com".into(),
                path: "/".into(),
                expires: Some(999.0),
                size: Some(12),
                http_only: true,
                secure: true,
                session: Some(false),
                same_site: "None".into(),
            }],
            user_agent: "test-ua".to_string(),
            turnstile_token: None,
        }
    }

    fn req(cmd: &str, url: &str) -> Request {
        Request {
            cmd: cmd.into(),
            url: url.into(),
            session: None,
            session_ttl_minutes: 0,
            max_timeout: 60000,
            cookies: vec![],
            post_data: String::new(),
            content_type: String::new(),
            headers: Default::default(),
            proxy: None,
            return_only_cookies: false,
            wait_in_seconds: None,
            return_screenshot: false,
            disable_media: false,
            tabs_till_verify: None,
        }
    }

    #[tokio::test]
    async fn request_get_success() {
        let state = mock_state(Ok(ok_solve_result()));
        let req = req("request.get", "https://example.com/");
        req.validate().unwrap();
        let resp = handle_command(&req, &state).await.unwrap();
        assert_eq!(resp.status, "ok");
        assert_eq!(resp.solution.as_ref().unwrap().status, 200);
        assert_eq!(resp.solution.as_ref().unwrap().cookies.len(), 1);
    }

    #[tokio::test]
    async fn request_get_backend_error() {
        let state = mock_state(Err(BackendError::NotChallenged));
        let req = req("request.get", "https://example.com/");
        let err = handle_command(&req, &state).await.unwrap_err();
        assert!(
            err.message()
                .contains("did not present a Cloudflare challenge")
        );
    }

    #[tokio::test]
    async fn sessions_create_auto_id() {
        let state = mock_state(Err(BackendError::NotChallenged));
        let req = req("sessions.create", "");
        let resp = handle_command(&req, &state).await.unwrap();
        assert_eq!(resp.status, "ok");
        assert_eq!(resp.sessions.as_ref().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sessions_list_and_destroy() {
        let state = mock_state(Err(BackendError::NotChallenged));
        let create = Request {
            cmd: "sessions.create".into(),
            url: String::new(),
            session: Some("abc".into()),
            session_ttl_minutes: 0,
            max_timeout: 0,
            cookies: vec![],
            post_data: String::new(),
            content_type: String::new(),
            headers: Default::default(),
            proxy: None,
            return_only_cookies: false,
            wait_in_seconds: None,
            return_screenshot: false,
            disable_media: false,
            tabs_till_verify: None,
        };
        handle_command(&create, &state).await.unwrap();
        let list = req("sessions.list", "");
        let resp = handle_command(&list, &state).await.unwrap();
        assert_eq!(resp.sessions.as_ref().unwrap(), &vec!["abc".to_string()]);
        let destroy = Request {
            cmd: "sessions.destroy".into(),
            url: String::new(),
            session: Some("abc".into()),
            session_ttl_minutes: 0,
            max_timeout: 0,
            cookies: vec![],
            post_data: String::new(),
            content_type: String::new(),
            headers: Default::default(),
            proxy: None,
            return_only_cookies: false,
            wait_in_seconds: None,
            return_screenshot: false,
            disable_media: false,
            tabs_till_verify: None,
        };
        let resp = handle_command(&destroy, &state).await.unwrap();
        assert_eq!(resp.status, "ok");
    }
}
