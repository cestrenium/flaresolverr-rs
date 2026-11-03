//! Command dispatch: take a validated `Request` + `AppState` and produce a
//! FlareSolverr-compatible `Response`.

use std::time::Duration;

use crate::api::{ok_response, Request, Response, Solution};
use crate::backend::{SolveOptions, SolveResult};
use crate::error::ApiError;
use crate::AppState;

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

/// `request.get` / `request.post`.
async fn handle_request(
    req: &Request,
    state: &AppState,
    start_ms: i64,
) -> Result<Response, ApiError> {
    // Resolve the proxy: session proxy (if session) takes precedence, else the
    // server default.
    let proxy = if let Some(sid) = &req.session {
        match state.sessions.get(sid) {
            Ok(entry) => entry.proxy.clone(),
            Err(_) => return Err(ApiError::SessionNotFound),
        }
    } else {
        state.config.proxy.clone()
    };

    let options = SolveOptions { proxy };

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

    let solution = Solution {
        url,
        status,
        response: html,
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
    let proxy = state.config.proxy.clone();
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
    use crate::backend::{SolveOptions, Solver};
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
        assert!(err
            .message()
            .contains("did not present a Cloudflare challenge"));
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
        };
        let resp = handle_command(&destroy, &state).await.unwrap();
        assert_eq!(resp.status, "ok");
    }
}
