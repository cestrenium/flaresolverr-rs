//! Shadowsocks proxy support.
//!
//! When the `--proxy` flag receives an `ss://` URL, this module starts a
//! local SOCKS5 proxy server (on a random localhost port) that forwards
//! traffic through the shadowsocks server. The local SOCKS5 address is then
//! passed to cfsolve/wreq as `socks5h://127.0.0.1:<port>`.
//!
//! The proxy runs in a background tokio task for the lifetime of the server.

use std::sync::Arc;

use anyhow::Result;
use shadowsocks::ServerAddr;
use shadowsocks::config::{Mode, ServerConfig};
use shadowsocks_service::config::ServerInstanceConfig;
use shadowsocks_service::local::context::ServiceContext;
use shadowsocks_service::local::loadbalancing::ping_balancer::PingBalancerBuilder;
use shadowsocks_service::local::socks::SocksBuilder;

/// Parse an `ss://` URL and start a local SOCKS5 proxy.
///
/// Returns the local `socks5h://127.0.0.1:<port>` URL that cfsolve/wreq
/// can use as a proxy.
pub async fn start_shadowsocks_proxy(ss_url: &str) -> Result<String> {
    let server_config = ServerConfig::from_url(ss_url)
        .map_err(|e| anyhow::anyhow!("invalid shadowsocks URL: {e}"))?;

    // Bind a random localhost port
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let local_addr = listener.local_addr()?;
    drop(listener);

    let context = Arc::new(ServiceContext::new());
    let mut balancer_builder = PingBalancerBuilder::new(context.clone(), Mode::TcpOnly);
    balancer_builder.add_server(ServerInstanceConfig::with_server_config(server_config));
    let balancer = balancer_builder
        .build()
        .await
        .map_err(|e| anyhow::anyhow!("failed to build shadowsocks balancer: {e}"))?;

    let client_config = ServerAddr::from(local_addr);
    let mut socks_builder = SocksBuilder::new(client_config, balancer);
    socks_builder.set_mode(Mode::TcpOnly);
    let socks_server = socks_builder
        .build()
        .await
        .map_err(|e| anyhow::anyhow!("failed to build SOCKS5 server: {e}"))?;

    let listen_addr = local_addr;
    tokio::spawn(async move {
        tracing::info!(addr = %listen_addr, "shadowsocks SOCKS5 proxy started");
        if let Err(e) = socks_server.run().await {
            tracing::error!("shadowsocks proxy error: {e}");
        }
    });

    let proxy_url = format!("socks5h://{local_addr}");
    tracing::info!(%proxy_url, "shadowsocks proxy ready");
    Ok(proxy_url)
}

/// Check if a URL is a shadowsocks URL (`ss://`).
pub fn is_shadowsocks_url(url: &str) -> bool {
    url.starts_with("ss://") || url.starts_with("ssr://")
}

/// If the proxy URL is an `ss://` URL, start a local SOCKS5 proxy and return
/// the local `socks5h://127.0.0.1:<port>` URL. Otherwise, return the original
/// URL unchanged.
pub async fn resolve_proxy(proxy: &Option<String>) -> Result<Option<String>> {
    match proxy {
        Some(url) if is_shadowsocks_url(url) => {
            let local_url = start_shadowsocks_proxy(url).await?;
            Ok(Some(local_url))
        }
        _ => Ok(proxy.clone()),
    }
}
