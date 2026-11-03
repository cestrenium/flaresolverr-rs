//! Configuration: parsed from environment variables and CLI flags.

use clap::Parser;

/// FlareSolverr-rs server configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// HTTP bind address.
    pub bind_addr: String,
    /// HTTP port (FlareSolverr default: 8191).
    pub port: u16,
    /// Path to the cfsolve fingerprint profile JSON.
    pub profile: String,
    /// Default per-request timeout (ms).
    pub request_timeout_ms: i64,
    /// Optional outbound proxy URL (http/https/socks5/socks5h).
    pub proxy: Option<String>,
    /// Log filter (e.g. `info`, `debug`, `flaresolverr_rs=trace`).
    pub log_level: String,
    /// Strict Content-Type checking on `POST /v1`.
    pub strict_content_type: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0".to_string(),
            port: 8191,
            profile: std::env::var("CFSOLVE_PROFILE")
                .unwrap_or_else(|_| "../cfsolve/profiles/safari-26-ios.json".to_string()),
            request_timeout_ms: crate::api::DEFAULT_MAX_TIMEOUT_MS,
            proxy: None,
            log_level: "info".to_string(),
            strict_content_type: true,
        }
    }
}

/// CLI arguments (parsed by clap; env vars are also accepted).
#[derive(Parser, Debug)]
#[command(name = "flaresolverr-rs", version = crate::VERSION, about = "FlareSolverr-compatible API server backed by cfsolve")]
pub struct Cli {
    /// HTTP bind address
    #[arg(long, env = "BIND_ADDR", default_value = "0.0.0.0")]
    pub bind_addr: String,
    /// HTTP port
    #[arg(long, env = "PORT", default_value_t = 8191)]
    pub port: u16,
    /// Path to the cfsolve fingerprint profile JSON
    #[arg(
        long,
        env = "CFSOLVE_PROFILE",
        default_value = "../cfsolve/profiles/safari-26-ios.json"
    )]
    pub profile: String,
    /// Default per-request timeout in milliseconds
    #[arg(long, env = "REQUEST_TIMEOUT_MS", default_value_t = crate::api::DEFAULT_MAX_TIMEOUT_MS)]
    pub request_timeout_ms: i64,
    /// Optional outbound proxy URL (http/https/socks5/socks5h)
    #[arg(long, env = "PROXY")]
    pub proxy: Option<String>,
    /// Log level (e.g. info, debug)
    #[arg(long, env = "LOG_LEVEL", default_value = "info")]
    pub log_level: String,
    /// Disable strict Content-Type checking (accept any content type on POST /v1)
    #[arg(long, env = "STRICT_CONTENT_TYPE_FALSE")]
    pub no_strict_content_type: bool,
}

impl Config {
    /// Build a `Config` from CLI args (which themselves accept env vars).
    pub fn from_cli(cli: &Cli) -> Self {
        Self {
            bind_addr: cli.bind_addr.clone(),
            port: cli.port,
            profile: cli.profile.clone(),
            request_timeout_ms: cli.request_timeout_ms,
            proxy: cli.proxy.clone(),
            log_level: cli.log_level.clone(),
            strict_content_type: !cli.no_strict_content_type,
        }
    }

    /// The full socket address to bind.
    pub fn socket_addr(&self) -> String {
        format!("{}:{}", self.bind_addr, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let c = Config::default();
        assert_eq!(c.port, 8191);
        assert_eq!(c.request_timeout_ms, 60_000);
        assert!(c.strict_content_type);
        assert!(c.proxy.is_none());
    }

    #[test]
    fn socket_addr_formats() {
        let c = Config {
            bind_addr: "127.0.0.1".into(),
            port: 9999,
            ..Default::default()
        };
        assert_eq!(c.socket_addr(), "127.0.0.1:9999");
    }
}
