//! FlareSolverr-compatible request/response types, (de)serialization, and
//! validation. See `API.md` (on the `development-docs` branch) for the full
//! specification.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Request types
// ---------------------------------------------------------------------------

/// The incoming `POST /v1` request body.
#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub cmd: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default, alias = "session_ttl_minutes")]
    pub session_ttl_minutes: i32,
    #[serde(default, rename = "maxTimeout", alias = "max_timeout")]
    pub max_timeout: i64,
    #[serde(default)]
    pub cookies: Vec<RequestCookie>,
    #[serde(default, rename = "postData", alias = "post_data")]
    pub post_data: String,
    #[serde(default, rename = "contentType", alias = "content_type")]
    pub content_type: String,
    #[serde(default)]
    pub headers: std::collections::HashMap<String, String>,
    /// Per-request proxy, matching FlareSolverr's format:
    /// `{"url": "http://...", "username": "...", "password": "..."}`.
    /// Overrides the server's default PROXY for this request.
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
    /// Only return cookies; strip the response body and headers.
    #[serde(default, rename = "returnOnlyCookies")]
    pub return_only_cookies: bool,
    /// Seconds to wait after solving before returning the page.
    #[serde(default, rename = "waitInSeconds")]
    pub wait_in_seconds: Option<u64>,
    // Browser-only fields (accepted but not supported by cfsolve):
    #[serde(default, rename = "returnScreenshot")]
    pub return_screenshot: bool,
    #[serde(default, rename = "disableMedia")]
    pub disable_media: bool,
    #[serde(default, rename = "tabs_till_verify")]
    pub tabs_till_verify: Option<u32>,
}

/// Per-request or per-session proxy configuration, matching FlareSolverr's format.
#[derive(Debug, Clone, Deserialize)]
pub struct ProxyConfig {
    pub url: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

impl ProxyConfig {
    /// Resolve the proxy into a URL string suitable for cfsolve/wreq.
    /// Returns `None` if the URL is empty, which disables the proxy for
    /// this request (overriding the server's default PROXY).
    /// If username/password are provided, they are embedded in the URL:
    /// `http://user:pass@host:port`
    pub fn to_proxy_url(&self) -> Option<String> {
        if self.url.is_empty() {
            return None;
        }
        match (&self.username, &self.password) {
            (Some(user), Some(pass)) => {
                if let Some(scheme_end) = self.url.find("://") {
                    let scheme = &self.url[..scheme_end + 3];
                    let rest = &self.url[scheme_end + 3..];
                    Some(format!("{scheme}{user}:{pass}@{rest}"))
                } else {
                    Some(self.url.clone())
                }
            }
            _ => Some(self.url.clone()),
        }
    }
}

/// A cookie supplied by the client in the request body.
#[derive(Debug, Clone, Deserialize)]
pub struct RequestCookie {
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, rename = "httpOnly")]
    pub http_only: bool,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// The envelope returned by every `POST /v1` call (and by `GET /health`).
#[derive(Debug, Clone, Serialize)]
pub struct Response {
    pub status: String,
    pub message: String,
    #[serde(rename = "startTimestamp")]
    pub start_timestamp: i64,
    #[serde(rename = "endTimestamp")]
    pub end_timestamp: i64,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solution: Option<Solution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<String>>,
}

/// The error-only envelope (no `solution`/`sessions`).
#[derive(Debug, Clone, Serialize)]
pub struct ErrorResponse {
    pub status: String,
    pub message: String,
    #[serde(rename = "startTimestamp")]
    pub start_timestamp: i64,
    #[serde(rename = "endTimestamp")]
    pub end_timestamp: i64,
    pub version: String,
}

/// The solved page details.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Solution {
    pub url: String,
    pub status: i32,
    pub response: String,
    pub cookies: Vec<Cookie>,
    #[serde(rename = "userAgent")]
    pub user_agent: String,
    #[serde(rename = "turnstile_token", skip_serializing_if = "Option::is_none")]
    pub turnstile_token: Option<String>,
}

/// A cookie in the response `solution.cookies` array.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i32>,
    #[serde(rename = "httpOnly")]
    pub http_only: bool,
    pub secure: bool,
    #[serde(rename = "session", skip_serializing_if = "Option::is_none")]
    pub session: Option<bool>,
    #[serde(rename = "sameSite", skip_serializing_if = "String::is_empty")]
    pub same_site: String,
}

/// The `GET /` service-information body.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceInfo {
    pub msg: String,
    pub version: String,
    #[serde(rename = "userAgent")]
    pub user_agent: String,
}

/// The `GET /health` body.
#[derive(Debug, Clone, Serialize)]
pub struct HealthResponse {
    pub status: String,
    pub message: String,
    pub version: String,
    #[serde(rename = "userAgent")]
    pub user_agent: String,
    #[serde(rename = "startTimestamp")]
    pub start_timestamp: i64,
    #[serde(rename = "endTimestamp")]
    pub end_timestamp: i64,
}

// ---------------------------------------------------------------------------
// Constants & validation
// ---------------------------------------------------------------------------

/// Default `maxTimeout` (ms) when the client omits it or sends 0.
pub const DEFAULT_MAX_TIMEOUT_MS: i64 = 60_000;
/// Hard cap on `maxTimeout` (ms).
pub const MAX_TIMEOUT_MS: i64 = 600_000;
/// Default session TTL (minutes).
pub const DEFAULT_SESSION_TTL_MINUTES: i32 = 30;
/// Maximum session TTL (minutes, 24h).
pub const MAX_SESSION_TTL_MINUTES: i32 = 1440;
/// Maximum number of concurrent sessions.
pub const MAX_SESSIONS: usize = 20;

impl Request {
    /// Validate the request, returning the command if valid.
    pub fn validate(&self) -> Result<(), crate::error::ApiError> {
        use crate::error::ApiError;

        // cmd
        let cmd = self.cmd.trim();
        if cmd.is_empty() {
            return Err(ApiError::MissingField("cmd"));
        }
        if self.cmd.len() > 64 {
            return Err(ApiError::InvalidValue {
                field: "cmd",
                reason: "exceeds maximum length of 64".to_string(),
            });
        }
        match cmd {
            "request.get" | "request.post" | "sessions.create" | "sessions.list"
            | "sessions.destroy" => {}
            other => return Err(ApiError::UnknownCommand(other.to_string())),
        }

        // url (required for requests)
        if matches!(cmd, "request.get" | "request.post") {
            if self.url.is_empty() {
                return Err(ApiError::MissingField("url"));
            }
            if self.url.len() > 8192 {
                return Err(ApiError::InvalidValue {
                    field: "url",
                    reason: "exceeds maximum length of 8192".to_string(),
                });
            }
            let scheme = self
                .url
                .split("://")
                .next()
                .filter(|_s| self.url.contains("://"))
                .unwrap_or("");
            if !matches!(scheme, "http" | "https") {
                return Err(ApiError::InvalidValue {
                    field: "url",
                    reason: format!("scheme must be http or https, got: {scheme}"),
                });
            }
        }

        // maxTimeout
        if self.max_timeout < 0 {
            return Err(ApiError::InvalidValue {
                field: "maxTimeout",
                reason: "cannot be negative".to_string(),
            });
        }
        if self.max_timeout > MAX_TIMEOUT_MS {
            return Err(ApiError::InvalidValue {
                field: "maxTimeout",
                reason: format!("exceeds maximum of {MAX_TIMEOUT_MS} ms"),
            });
        }

        // postData for request.post
        if cmd == "request.post" && self.post_data.is_empty() {
            return Err(ApiError::MissingField("postData"));
        }
        if self.post_data.len() > 256 * 1024 {
            return Err(ApiError::InvalidValue {
                field: "postData",
                reason: "exceeds maximum size of 256KB".to_string(),
            });
        }

        // contentType
        if !self.content_type.is_empty()
            && !matches!(
                self.content_type.as_str(),
                "application/json" | "application/x-www-form-urlencoded"
            )
        {
            return Err(ApiError::InvalidValue {
                field: "contentType",
                reason: "must be 'application/json' or 'application/x-www-form-urlencoded'"
                    .to_string(),
            });
        }

        // cookies
        if self.cookies.len() > 100 {
            return Err(ApiError::InvalidValue {
                field: "cookies",
                reason: "too many (maximum 100)".to_string(),
            });
        }
        for c in &self.cookies {
            if c.name.is_empty() {
                return Err(ApiError::InvalidValue {
                    field: "cookies",
                    reason: "cookie name cannot be empty".to_string(),
                });
            }
            if c.name.len() > 256 {
                return Err(ApiError::InvalidValue {
                    field: "cookies",
                    reason: "cookie name exceeds 256 characters".to_string(),
                });
            }
            if c.value.len() > 4096 {
                return Err(ApiError::InvalidValue {
                    field: "cookies",
                    reason: "cookie value exceeds 4096 characters".to_string(),
                });
            }
            if c.path.contains("..") {
                return Err(ApiError::InvalidValue {
                    field: "cookies",
                    reason: "cookie path cannot contain '..'".to_string(),
                });
            }
        }

        // headers
        if self.headers.len() > 50 {
            return Err(ApiError::InvalidValue {
                field: "headers",
                reason: "too many (maximum 50)".to_string(),
            });
        }

        // session TTL
        if self.session_ttl_minutes < 0 {
            return Err(ApiError::InvalidValue {
                field: "session_ttl_minutes",
                reason: "cannot be negative".to_string(),
            });
        }
        if self.session_ttl_minutes > MAX_SESSION_TTL_MINUTES {
            return Err(ApiError::InvalidValue {
                field: "session_ttl_minutes",
                reason: format!("exceeds maximum of {MAX_SESSION_TTL_MINUTES}"),
            });
        }

        // session id (when supplied)
        if let Some(id) = &self.session
            && !id.is_empty()
        {
            validate_session_id(id)?;
        }

        Ok(())
    }

    /// Effective max timeout (default + clamp).
    pub fn effective_timeout_ms(&self) -> i64 {
        if self.max_timeout == 0 {
            DEFAULT_MAX_TIMEOUT_MS
        } else {
            self.max_timeout.min(MAX_TIMEOUT_MS)
        }
    }
}

/// Validate a session ID: 1–128 chars, alphanumeric + `-`/`_`.
fn validate_session_id(id: &str) -> Result<(), crate::error::ApiError> {
    use crate::error::ApiError;
    if id.is_empty() || id.len() > 128 {
        return Err(ApiError::InvalidValue {
            field: "session",
            reason: "must be 1–128 characters".to_string(),
        });
    }
    let bad = id
        .chars()
        .find(|c| !c.is_ascii_alphanumeric() && *c != '-' && *c != '_');
    if let Some(c) = bad {
        return Err(ApiError::InvalidValue {
            field: "session",
            reason: format!("invalid character {c:?} (use alphanumeric, hyphens, underscores)"),
        });
    }
    Ok(())
}

/// Build a success response envelope.
pub fn ok_response(
    message: &str,
    start_ms: i64,
    solution: Option<Solution>,
    sessions: Option<Vec<String>>,
) -> Response {
    Response {
        status: "ok".to_string(),
        message: message.to_string(),
        start_timestamp: start_ms,
        end_timestamp: crate::error::ms_now(),
        version: crate::VERSION.to_string(),
        solution,
        sessions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(cmd: &str) -> Request {
        Request {
            cmd: cmd.into(),
            url: "https://example.com/".into(),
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

    #[test]
    fn missing_cmd_rejected() {
        let mut r = req("request.get");
        r.cmd = "".into();
        assert!(matches!(
            r.validate(),
            Err(crate::error::ApiError::MissingField("cmd"))
        ));
    }

    #[test]
    fn unknown_command_rejected() {
        let mut r = req("request.get");
        r.cmd = "bogus".into();
        assert!(matches!(
            r.validate(),
            Err(crate::error::ApiError::UnknownCommand(_))
        ));
    }

    #[test]
    fn request_get_requires_url() {
        let mut r = req("request.get");
        r.url = "".into();
        assert!(matches!(
            r.validate(),
            Err(crate::error::ApiError::MissingField("url"))
        ));
    }

    #[test]
    fn bad_url_scheme_rejected() {
        let mut r = req("request.get");
        r.url = "ftp://example.com/".into();
        assert!(r.validate().is_err());
    }

    #[test]
    fn request_post_requires_postdata() {
        let mut r = req("request.post");
        r.post_data = "".into();
        assert!(matches!(
            r.validate(),
            Err(crate::error::ApiError::MissingField("postData"))
        ));
    }

    #[test]
    fn negative_timeout_rejected() {
        let mut r = req("request.get");
        r.max_timeout = -1;
        assert!(r.validate().is_err());
    }

    #[test]
    fn oversized_timeout_rejected() {
        let mut r = req("request.get");
        r.max_timeout = MAX_TIMEOUT_MS + 1;
        assert!(r.validate().is_err());
    }

    #[test]
    fn valid_request_passes() {
        let r = req("request.get");
        assert!(r.validate().is_ok());
    }

    #[test]
    fn effective_timeout_defaults_and_clamps() {
        let mut r = req("request.get");
        r.max_timeout = 0;
        assert_eq!(r.effective_timeout_ms(), DEFAULT_MAX_TIMEOUT_MS);
        r.max_timeout = MAX_TIMEOUT_MS + 1000;
        assert_eq!(r.effective_timeout_ms(), MAX_TIMEOUT_MS);
    }

    #[test]
    fn too_many_cookies_rejected() {
        let mut r = req("request.get");
        r.cookies = (0..101)
            .map(|i| RequestCookie {
                name: format!("c{i}"),
                value: "v".into(),
                domain: String::new(),
                path: String::new(),
                secure: false,
                http_only: false,
            })
            .collect();
        assert!(r.validate().is_err());
    }

    #[test]
    fn cookie_path_traversal_rejected() {
        let mut r = req("request.get");
        r.cookies = vec![RequestCookie {
            name: "x".into(),
            value: "y".into(),
            domain: String::new(),
            path: "/../etc".into(),
            secure: false,
            http_only: false,
        }];
        assert!(r.validate().is_err());
    }

    #[test]
    fn bad_session_id_rejected() {
        let mut r = req("request.get");
        r.session = Some("has spaces!".into());
        assert!(r.validate().is_err());
    }

    #[test]
    fn good_session_id_accepted() {
        let mut r = req("request.get");
        r.session = Some("valid-session_id-123".into());
        assert!(r.validate().is_ok());
    }

    #[test]
    fn deserializes_full_request() {
        let json = r#"{"cmd":"request.get","url":"https://x.com/","maxTimeout":30000,"session":"s1","session_ttl_minutes":10}"#;
        let r: Request = serde_json::from_str(json).unwrap();
        assert_eq!(r.cmd, "request.get");
        assert_eq!(r.max_timeout, 30000);
        assert_eq!(r.session.as_deref(), Some("s1"));
        assert_eq!(r.session_ttl_minutes, 10);
    }

    #[test]
    fn response_serializes_with_camel_case() {
        let resp = ok_response("ok", 1000, None, Some(vec!["s1".into()]));
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"startTimestamp\":1000"));
        assert!(json.contains("\"endTimestamp\":"));
        assert!(json.contains("\"sessions\":[\"s1\"]"));
        assert!(!json.contains("\"solution\""));
    }
}
