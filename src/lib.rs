//! flaresolverr-rs — a FlareSolverr-compatible API server backed by
//! [`cfsolve`] (no real browser).
//!
//! See `ARCHITECTURE.md` (on the `development-docs` branch) for the module
//! layout and concurrency model.

pub mod api;
pub mod backend;
pub mod config;
pub mod dispatch;
pub mod error;
pub mod server;
pub mod session;

/// Package version, reported in every API response's `version` field.
/// Follows `v0.x.x`.
pub const VERSION: &str = "v0.1.4";

/// Shared application state, passed to every axum handler via `axum::State`.
#[derive(Clone)]
pub struct AppState {
    pub solver: std::sync::Arc<dyn backend::Solver>,
    pub sessions: std::sync::Arc<session::SessionRegistry>,
    pub config: std::sync::Arc<config::Config>,
    pub started_at_ms: i64,
}
