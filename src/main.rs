//! flaresolverr-rs entry point: parse config, load the cfsolve profile, and
//! serve the FlareSolverr-compatible API.

use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use tracing_subscriber::EnvFilter;

use flaresolverr_rs::api::DEFAULT_SESSION_TTL_MINUTES;
use flaresolverr_rs::backend::{CfsolveSolver, Solver};
use flaresolverr_rs::config::{Cli, Config};
use flaresolverr_rs::error::ms_now;
use flaresolverr_rs::server;
use flaresolverr_rs::{AppState, VERSION};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut config = Config::from_cli(&cli);

    // Logging.
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.log_level));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    tracing::info!(version = VERSION, "flaresolverr-rs starting");
    tracing::info!(profile = %config.profile, "loading cfsolve fingerprint profile");
    tracing::info!(data_dir = %config.data_dir.display(), "session persistence directory");

    // Resolve proxy: if --proxy ss://..., start a local SOCKS5 proxy
    // that forwards through the shadowsocks server.
    let resolved_proxy = flaresolverr_rs::shadowsocks_proxy::resolve_proxy(&config.proxy)
        .await
        .map_err(|e| anyhow::anyhow!("failed to start shadowsocks proxy: {e}"))?;
    if resolved_proxy != config.proxy {
        tracing::info!(
            original = ?config.proxy,
            resolved = ?resolved_proxy,
            "shadowsocks proxy resolved to local SOCKS5"
        );
        config.proxy = resolved_proxy;
    }

    // Load the cfsolve backend once (blocking file IO + BoringSSL init).
    let solver = CfsolveSolver::new(&config.profile)
        .map_err(|e| anyhow::anyhow!("failed to initialize cfsolve backend: {e}"))?;
    let ua = solver.user_agent_str();
    tracing::info!(user_agent = ua, "cfsolve backend ready");

    let solver: Arc<dyn Solver> = Arc::new(solver);

    let state = AppState {
        solver,
        sessions: Arc::new(flaresolverr_rs::session::SessionRegistry::with_persistence(
            Duration::from_secs((DEFAULT_SESSION_TTL_MINUTES as u64) * 60),
            config.data_dir.clone(),
        )),
        config: Arc::new(config.clone()),
        started_at_ms: ms_now(),
    };

    let addr = config.socket_addr();
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "HTTP server listening");

    axum::serve(listener, server::app(state))
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("shutdown complete");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
