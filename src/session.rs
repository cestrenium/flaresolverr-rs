//! Session registry. cfsolve has no persistent browser context between solves,
//! so a "session" here is a cookie store + metadata — see `BACKEND.md`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;

use crate::api::{Cookie, MAX_SESSIONS};
use crate::error::ApiError;

/// A session entry.
#[derive(Debug)]
pub struct SessionEntry {
    /// The session's ID.
    pub id: String,
    /// Outbound proxy pinned to this session.
    pub proxy: Option<String>,
    /// Cookies extracted from the most recent solve.
    pub cookies: Vec<Cookie>,
    /// Absolute instant at which the session expires.
    pub expires_at: Instant,
    /// Last-used instant.
    pub last_used: Instant,
}

impl SessionEntry {
    fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires_at
    }
}

/// A concurrency-safe session registry.
pub struct SessionRegistry {
    sessions: DashMap<String, Arc<SessionEntry>>,
    default_ttl: Duration,
}

impl SessionRegistry {
    /// Create a registry with the given default TTL.
    pub fn new(default_ttl: Duration) -> Self {
        Self {
            sessions: DashMap::new(),
            default_ttl,
        }
    }

    /// Create a session. If `id` is `None`, a UUID is generated. If the ID
    /// already exists, returns `SessionAlreadyExists` (idempotent: the caller
    /// maps this to the FlareSolverr "Session already exists." message).
    pub fn create(
        &self,
        id: Option<String>,
        ttl_minutes: i32,
        proxy: Option<String>,
    ) -> Result<String, ApiError> {
        // Expire stale sessions opportunistically.
        self.evict_expired();

        let id = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        if self.sessions.contains_key(&id) {
            return Err(ApiError::SessionAlreadyExists);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(ApiError::TooManySessions);
        }

        let ttl = effective_ttl(self.default_ttl, ttl_minutes);
        let now = Instant::now();
        let entry = Arc::new(SessionEntry {
            id: id.clone(),
            proxy,
            cookies: Vec::new(),
            expires_at: now + ttl,
            last_used: now,
        });
        self.sessions.insert(id.clone(), entry);
        Ok(id)
    }

    /// List active (non-expired) session IDs.
    pub fn list(&self) -> Vec<String> {
        self.evict_expired();
        self.sessions.iter().map(|e| e.id.clone()).collect()
    }

    /// Destroy a session. Returns `SessionNotFound` if unknown.
    pub fn destroy(&self, id: &str) -> Result<(), ApiError> {
        self.evict_expired();
        if self.sessions.remove(id).is_some() {
            Ok(())
        } else {
            Err(ApiError::SessionNotFound)
        }
    }

    /// Look up a session; returns `SessionNotFound` if unknown or expired.
    pub fn get(&self, id: &str) -> Result<Arc<SessionEntry>, ApiError> {
        self.evict_expired();
        let entry = self
            .sessions
            .get(id)
            .map(|r| Arc::clone(&r))
            .ok_or(ApiError::SessionNotFound)?;
        if entry.is_expired(Instant::now()) {
            self.sessions.remove(id);
            return Err(ApiError::SessionNotFound);
        }
        Ok(entry)
    }

    /// Store cookies extracted from a solve into the session (if it exists),
    /// and refresh its expiry on activity.
    ///
    /// The registry stores `Arc<SessionEntry>`; we replace the inner `Arc` with
    /// a fresh one rather than mutating in place (which would require exclusive
    /// access to the `Arc`). Other holders of the old `Arc` keep their snapshot.
    pub fn store_cookies(&self, id: &str, cookies: Vec<Cookie>) {
        // Only update if the session still exists.
        if !self.sessions.contains_key(id) {
            return;
        }
        let now = Instant::now();
        let ttl = self.default_ttl;
        // Re-fetch and replace atomically. If the entry vanished between the
        // check and here, the insert is a no-op.
        if let Some(existing) = self.sessions.get(id) {
            let updated = Arc::new(SessionEntry {
                id: existing.id.clone(),
                proxy: existing.proxy.clone(),
                cookies,
                expires_at: now + ttl,
                last_used: now,
            });
            drop(existing);
            self.sessions.insert(id.to_string(), updated);
        }
    }

    /// Remove expired sessions.
    fn evict_expired(&self) {
        let now = Instant::now();
        self.sessions.retain(|_, e| !e.is_expired(now));
    }

    /// Number of active sessions (for diagnostics/health).
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Whether the registry has any active sessions.
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

/// Compute the effective TTL from the default and a per-session override (min).
fn effective_ttl(default: Duration, ttl_minutes: i32) -> Duration {
    if ttl_minutes > 0 {
        Duration::from_secs((ttl_minutes as u64) * 60)
    } else {
        default
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn ttl(min: u64) -> Duration {
        Duration::from_secs(min * 60)
    }

    #[tokio::test]
    async fn create_auto_generates_id() {
        let reg = SessionRegistry::new(ttl(30));
        let id = reg.create(None, 0, None).unwrap();
        assert!(!id.is_empty());
        assert_eq!(reg.len(), 1);
    }

    #[tokio::test]
    async fn create_explicit_id() {
        let reg = SessionRegistry::new(ttl(30));
        let id = reg.create(Some("my-session".into()), 0, None).unwrap();
        assert_eq!(id, "my-session");
    }

    #[tokio::test]
    async fn duplicate_is_idempotent_error() {
        let reg = SessionRegistry::new(ttl(30));
        reg.create(Some("dup".into()), 0, None).unwrap();
        match reg.create(Some("dup".into()), 0, None) {
            Err(ApiError::SessionAlreadyExists) => {}
            other => panic!("expected SessionAlreadyExists, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn list_and_destroy() {
        let reg = SessionRegistry::new(ttl(30));
        reg.create(Some("a".into()), 0, None).unwrap();
        reg.create(Some("b".into()), 0, None).unwrap();
        let mut list = reg.list();
        list.sort();
        assert_eq!(list, vec!["a".to_string(), "b".to_string()]);

        reg.destroy("a").unwrap();
        assert_eq!(reg.list(), vec!["b".to_string()]);

        match reg.destroy("nope") {
            Err(ApiError::SessionNotFound) => {}
            other => panic!("expected SessionNotFound, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn get_unknown() {
        let reg = SessionRegistry::new(ttl(30));
        assert!(matches!(reg.get("ghost"), Err(ApiError::SessionNotFound)));
    }

    #[tokio::test]
    async fn max_sessions_enforced() {
        let reg = SessionRegistry::new(ttl(30));
        for i in 0..MAX_SESSIONS {
            reg.create(Some(format!("s{i}")), 0, None).unwrap();
        }
        match reg.create(Some("overflow".into()), 0, None) {
            Err(ApiError::TooManySessions) => {}
            other => panic!("expected TooManySessions, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn store_cookies_updates_session() {
        let reg = SessionRegistry::new(ttl(30));
        let id = reg.create(Some("c".into()), 0, None).unwrap();
        let cookies = vec![Cookie {
            name: "cf_clearance".into(),
            value: "abc".into(),
            domain: ".x.com".into(),
            path: "/".into(),
            expires: Some(123.0),
            size: Some(13),
            http_only: true,
            secure: true,
            session: Some(false),
            same_site: "None".into(),
        }];
        reg.store_cookies(&id, cookies);
        let entry = reg.get(&id).unwrap();
        assert_eq!(entry.cookies.len(), 1);
        assert_eq!(entry.cookies[0].name, "cf_clearance");
    }
}
