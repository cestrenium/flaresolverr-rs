//! Challenge-solving backend abstraction and the `cfsolve` implementation.
//!
//! A [`Solver`] trait decouples the HTTP/dispatch layer from the backend so
//! that the API can be unit-tested with a mock. The production implementation
//! [`CfsolveSolver`] wraps an `Arc<cfsolve::Browser>` (shared, `Send + Sync`).

use std::sync::Arc;

use async_trait::async_trait;

use crate::api::Cookie;
use crate::error::{from_cfsolve_error, BackendError};

/// Per-solve options passed to the backend.
#[derive(Debug, Clone, Default)]
pub struct SolveOptions {
    /// Outbound proxy URL (http/https/socks5/socks5h).
    pub proxy: Option<String>,
}

/// The result of a plain HTTP fetch (cookie-replay fast path).
#[derive(Debug, Clone)]
pub struct FetchResult {
    /// Final URL after redirects.
    pub url: String,
    /// HTTP status code.
    pub status: i32,
    /// HTML body.
    pub html: String,
}

/// The result of solving/clearing a URL.
#[derive(Debug, Clone)]
pub struct SolveResult {
    /// Final URL after redirects.
    pub url: String,
    /// HTTP status code of the protected page.
    pub status: i32,
    /// HTML body of the protected page.
    pub html: String,
    /// Cookies extracted from the solve (including `cf_clearance`).
    pub cookies: Vec<Cookie>,
    /// The profile's User-Agent (best-effort extraction).
    pub user_agent: String,
    /// A Turnstile token, if the page held a widget rather than a challenge.
    pub turnstile_token: Option<String>,
}

/// Dyn-safe solving abstraction.
#[async_trait]
pub trait Solver: Send + Sync {
    /// Navigate to `url`, clear any Cloudflare challenge (or solve a Turnstile
    /// widget), and return the resulting page + cookies.
    async fn solve_url(
        &self,
        url: &str,
        options: &SolveOptions,
    ) -> Result<SolveResult, BackendError>;

    /// Fetch `url` using the provided cookies + user-agent (cookie-replay fast
    /// path). Returns the page if it loads successfully. The caller inspects the
    /// result (status code + HTML) to decide whether it's a normal page or a
    /// Cloudflare challenge, and falls back to `solve_url` when a challenge is
    /// detected.
    async fn fetch_with_cookies(
        &self,
        url: &str,
        cookies: &[Cookie],
        user_agent: &str,
        options: &SolveOptions,
    ) -> Result<FetchResult, BackendError>;

    /// The User-Agent advertised by the profile (for the `userAgent` field).
    fn user_agent(&self) -> Option<&str> {
        None
    }
}

// ---------------------------------------------------------------------------
// cfsolve implementation
// ---------------------------------------------------------------------------

/// Production backend backed by `cfsolve::Browser`.
pub struct CfsolveSolver {
    pub browser: Arc<cfsolve::Browser>,
    pub user_agent: String,
}

impl CfsolveSolver {
    /// Load the fingerprint profile and build a shared `Browser`.
    ///
    /// The profile's `transport.headers.User-Agent` is best-effort extracted for
    /// reporting in API responses; cfsolve uses the profile internally
    /// regardless.
    pub fn new(profile_path: &str) -> Result<Self, BackendError> {
        let browser = cfsolve::Browser::read(profile_path)
            .map_err(|e| BackendError::Other(format!("failed to load profile: {e:#}")))?;
        let user_agent = extract_user_agent(profile_path);
        Ok(Self {
            browser: Arc::new(browser),
            user_agent,
        })
    }

    /// The User-Agent advertised by the profile.
    pub fn user_agent_str(&self) -> &str {
        &self.user_agent
    }
}

#[async_trait]
impl Solver for CfsolveSolver {
    async fn solve_url(
        &self,
        url: &str,
        options: &SolveOptions,
    ) -> Result<SolveResult, BackendError> {
        let parsed: cfsolve::Url = url
            .parse()
            .map_err(|e| BackendError::Other(format!("invalid url: {e}")))?;

        let cfsolve_opts = cfsolve::Options {
            proxy: options.proxy.clone(),
            trusted_root: None,
            sink: None,
        };

        let outcome = self
            .browser
            .solve(&parsed, &cfsolve_opts)
            .await
            .map_err(from_cfsolve_error)?;

        match outcome {
            cfsolve::Outcome::Cleared(clearance) => {
                let page = &clearance.page;
                let mut cookies: Vec<Cookie> =
                    clearance.cookies.iter().map(convert_cookie).collect();
                // Ensure cf_clearance is present even if the cookie jar omits it.
                if !cookies.iter().any(|c| c.name == "cf_clearance") {
                    cookies.insert(
                        0,
                        Cookie {
                            name: "cf_clearance".to_string(),
                            value: clearance.clearance.clone(),
                            domain: host_of(&page.url),
                            path: "/".to_string(),
                            expires: None,
                            size: None,
                            http_only: true,
                            secure: true,
                            session: Some(false),
                            same_site: "None".to_string(),
                        },
                    );
                }
                Ok(SolveResult {
                    url: page.url.to_string(),
                    status: page.status.as_u16() as i32,
                    html: page.html.clone(),
                    cookies,
                    user_agent: self.user_agent.clone(),
                    turnstile_token: None,
                })
            }
            cfsolve::Outcome::Token(token) => {
                // A Turnstile widget was solved; no protected page is returned.
                Ok(SolveResult {
                    url: url.to_string(),
                    status: 200,
                    html: String::new(),
                    cookies: Vec::new(),
                    user_agent: self.user_agent.clone(),
                    turnstile_token: Some(token),
                })
            }
        }
    }

    fn user_agent(&self) -> Option<&str> {
        Some(&self.user_agent)
    }

    async fn fetch_with_cookies(
        &self,
        url: &str,
        cookies: &[Cookie],
        user_agent: &str,
        options: &SolveOptions,
    ) -> Result<FetchResult, BackendError> {
        use wreq::header::{HeaderMap, HeaderValue, COOKIE, USER_AGENT};

        let mut builder = wreq::Client::builder()
            .redirect(wreq::redirect::Policy::limited(10))
            .timeout(std::time::Duration::from_secs(30));

        if let Some(proxy_url) = &options.proxy {
            let proxy = wreq::Proxy::all(proxy_url)
                .map_err(|e| BackendError::Other(format!("invalid proxy: {e}")))?;
            builder = builder.proxy(proxy);
        }

        // Build a Cookie header from the stored cookies.
        let cookie_header = cookies
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ");

        let mut headers = HeaderMap::new();
        if !cookie_header.is_empty() {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&cookie_header)
                    .map_err(|e| BackendError::Other(format!("invalid cookie header: {e}")))?,
            );
        }
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(user_agent)
                .map_err(|e| BackendError::Other(format!("invalid UA: {e}")))?,
        );

        let client = builder
            .default_headers(headers)
            .build()
            .map_err(|e| BackendError::Other(format!("failed to build HTTP client: {e}")))?;

        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| BackendError::Network(format!("fetch failed: {e}")))?;

        let status = resp.status().as_u16() as i32;
        let final_url = resp.uri().to_string();
        let html = resp
            .text()
            .await
            .map_err(|e| BackendError::Network(format!("failed to read body: {e}")))?;

        Ok(FetchResult {
            url: final_url,
            status,
            html,
        })
    }
}

/// Convert a `wreq::cookie::Cookie` into an API cookie.
///
/// The vendored wreq's `Cookie` exposes: `http_only()`/`secure()` return `bool`,
/// `same_site_lax()`/`same_site_strict()` return `bool`, and `expires()`
/// returns `Option<SystemTime>`.
fn convert_cookie(c: &cfsolve::Cookie<'_>) -> Cookie {
    let name = c.name().to_string();
    let value = c.value().to_string();
    let size = (name.len() + value.len() + 1) as i32;
    let expires = c.expires().and_then(|st| {
        st.duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as f64)
            .ok()
    });
    let is_session = expires.is_none();
    let same_site = if c.same_site_strict() {
        "Strict"
    } else if c.same_site_lax() {
        "Lax"
    } else {
        "None"
    }
    .to_string();
    Cookie {
        name,
        value,
        domain: c.domain().map(|d| d.to_string()).unwrap_or_default(),
        path: c.path().map(|p| p.to_string()).unwrap_or_default(),
        expires,
        size: Some(size),
        http_only: c.http_only(),
        secure: c.secure(),
        session: Some(is_session),
        same_site,
    }
}

/// Extract the host portion of a URL (for the cf_clearance cookie domain).
fn host_of(url: &cfsolve::Url) -> String {
    let host = url.host_str().unwrap_or("");
    if host.starts_with('.') {
        host.to_string()
    } else {
        format!(".{host}")
    }
}

/// Best-effort extraction of the profile's User-Agent for reporting only.
/// cfsolve reads the profile itself; this is purely informational.
fn extract_user_agent(profile_path: &str) -> String {
    let fallback = "cfsolve (native solver)".to_string();
    let data = match std::fs::read_to_string(profile_path) {
        Ok(d) => d,
        Err(_) => return fallback,
    };
    extract_user_agent_from_json(&data).unwrap_or(fallback)
}

/// Extract User-Agent from a profile JSON string (for embedded profiles).
pub fn extract_user_agent_from_json(profile_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(profile_json).ok()?;
    v.get("transport")
        .and_then(|t| t.get("headers"))
        .and_then(|h| h.get("User-Agent"))
        .and_then(|ua| ua.as_str())
        .map(|s| s.to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_strips_path() {
        let u: cfsolve::Url = "https://example.com/path".parse().unwrap();
        assert_eq!(host_of(&u), ".example.com");
    }

    #[test]
    fn extract_user_agent_missing_file_returns_fallback() {
        let ua = extract_user_agent("/nonexistent/profile.json");
        assert_eq!(ua, "cfsolve (native solver)");
    }
}
