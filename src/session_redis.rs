//! Redis-backed session registry for serverless deployments.
//!
//! Uses Upstash Redis REST API (HTTPS, stateless) so sessions persist across
//! serverless function invocations. Each session is stored as a JSON object
//! with a TTL.
//!
//! Env vars:
//! - `UPSTASH_REDIS_REST_URL`: base URL (e.g. https://xxx.upstash.io)
//! - `UPSTASH_REDIS_REST_TOKEN`: bearer token for auth

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::{Cookie, MAX_SESSIONS};
use crate::error::ApiError;

const SESSION_KEY_PREFIX: &str = "session:";
const DEFAULT_TTL_SECONDS: u64 = 30 * 60; // 30 minutes

/// Serializable session for Redis storage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedisSession {
    pub id: String,
    pub proxy: Option<String>,
    pub cookies: Vec<Cookie>,
    pub created_unix: f64,
    pub last_used_unix: f64,
}

/// Redis-backed session registry using Upstash REST API.
pub struct RedisSessionRegistry {
    rest_url: String,
    rest_token: String,
    default_ttl: Duration,
}

impl RedisSessionRegistry {
    /// Create from environment variables. Returns None if Upstash env vars
    /// are not set (caller should fall back to in-memory).
    pub fn from_env(default_ttl: Duration) -> Option<Self> {
        let url = std::env::var("UPSTASH_REDIS_REST_URL").ok()?;
        let token = std::env::var("UPSTASH_REDIS_REST_TOKEN").ok()?;
        if url.is_empty() || token.is_empty() {
            return None;
        }
        Some(Self {
            rest_url: url.trim_end_matches('/').to_string(),
            rest_token: token,
            default_ttl,
        })
    }

    /// Create with explicit URL + token.
    pub fn new(url: String, token: String, default_ttl: Duration) -> Self {
        Self {
            rest_url: url.trim_end_matches('/').to_string(),
            rest_token: token,
            default_ttl,
        }
    }

    fn key(id: &str) -> String {
        format!("{SESSION_KEY_PREFIX}{id}")
    }

    /// Execute a Redis command via the Upstash REST API.
    async fn execute(&self, command: &[&str]) -> Result<serde_json::Value, ApiError> {
        let url = format!("{}/{}", self.rest_url, "pipeline");
        let body = serde_json::json!([command]);
        let client = wreq::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| ApiError::Internal(format!("HTTP client build: {e}")))?;
        let resp = client
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.rest_token))
            .header("Content-Type", "application/json")
            .body(serde_json::to_string(&body).unwrap_or_default())
            .send()
            .await
            .map_err(|e| ApiError::Internal(format!("Redis request: {e}")))?;
        let json: serde_json::Value = {
            let text = resp
                .text()
                .await
                .map_err(|e| ApiError::Internal(format!("Redis response read: {e}")))?;
            serde_json::from_str(&text)
                .map_err(|e| ApiError::Internal(format!("Redis response parse: {e}")))?
        };
        // Upstash returns [{result: ...}] for pipeline
        if let Some(arr) = json.as_array() {
            if let Some(first) = arr.first() {
                if let Some(err) = first.get("error") {
                    return Err(ApiError::Internal(format!(
                        "Redis error: {}",
                        err.as_str().unwrap_or("unknown")
                    )));
                }
                return Ok(first.get("result").cloned().unwrap_or(serde_json::Value::Null));
            }
        }
        // Single command response (non-pipeline)
        if let Some(err) = json.get("error") {
            return Err(ApiError::Internal(format!(
                "Redis error: {}",
                err.as_str().unwrap_or("unknown")
            )));
        }
        Ok(json.get("result").cloned().unwrap_or(serde_json::Value::Null))
    }

    /// Count active sessions (for MAX_SESSIONS check).
    pub async fn count(&self) -> Result<usize, ApiError> {
        let result = self.execute(&["DBSIZE"]).await?;
        Ok(result.as_i64().unwrap_or(0) as usize)
    }

    /// Create a session. If `id` is None, a UUID is generated.
    pub async fn create(
        &self,
        id: Option<String>,
        ttl_minutes: i32,
        proxy: Option<String>,
    ) -> Result<String, ApiError> {
        let id = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        // Check if already exists
        let existing = self.execute(&["GET", &Self::key(&id)]).await?;
        if !existing.is_null() {
            return Err(ApiError::SessionAlreadyExists);
        }

        // Check max sessions
        let count = self.count().await?;
        if count >= MAX_SESSIONS {
            return Err(ApiError::TooManySessions);
        }

        let ttl_secs = if ttl_minutes > 0 {
            (ttl_minutes as u64) * 60
        } else {
            self.default_ttl.as_secs()
        };

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);

        let session = RedisSession {
            id: id.clone(),
            proxy,
            cookies: Vec::new(),
            created_unix: now,
            last_used_unix: now,
        };
        let json = serde_json::to_string(&session)
            .map_err(|e| ApiError::Internal(format!("session serialize: {e}")))?;

        self.execute(&["SET", &Self::key(&id), &json, "EX", &ttl_secs.to_string()])
            .await?;

        Ok(id)
    }

    /// List active session IDs (via SCAN).
    pub async fn list(&self) -> Result<Vec<String>, ApiError> {
        let result = self
            .execute(&["KEYS", &format!("{SESSION_KEY_PREFIX}*")])
            .await?;
        let mut ids = Vec::new();
        if let Some(arr) = result.as_array() {
            for val in arr {
                if let Some(s) = val.as_str() {
                    if let Some(id) = s.strip_prefix(SESSION_KEY_PREFIX) {
                        ids.push(id.to_string());
                    }
                }
            }
        }
        Ok(ids)
    }

    /// Destroy a session.
    pub async fn destroy(&self, id: &str) -> Result<(), ApiError> {
        let result = self.execute(&["DEL", &Self::key(id)]).await?;
        let deleted = result.as_i64().unwrap_or(0);
        if deleted == 0 {
            return Err(ApiError::SessionNotFound);
        }
        Ok(())
    }

    /// Get a session by ID.
    pub async fn get(&self, id: &str) -> Result<RedisSession, ApiError> {
        let result = self.execute(&["GET", &Self::key(id)]).await?;
        if result.is_null() {
            return Err(ApiError::SessionNotFound);
        }
        let json_str = result
            .as_str()
            .ok_or_else(|| ApiError::Internal("Redis GET returned non-string".into()))?;
        let session: RedisSession = serde_json::from_str(json_str)
            .map_err(|e| ApiError::Internal(format!("session deserialize: {e}")))?;
        Ok(session)
    }

    /// Store cookies into a session and refresh its TTL.
    pub async fn store_cookies(&self, id: &str, cookies: Vec<Cookie>) -> Result<(), ApiError> {
        let mut session = self.get(id).await?;
        session.cookies = cookies;
        session.last_used_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let json = serde_json::to_string(&session)
            .map_err(|e| ApiError::Internal(format!("session serialize: {e}")))?;
        let ttl_secs = self.default_ttl.as_secs();
        self.execute(&[
            "SET",
            &Self::key(id),
            &json,
            "EX",
            &ttl_secs.to_string(),
        ])
        .await?;
        Ok(())
    }
}
