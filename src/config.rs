//! Configuration: parsed from environment variables and CLI flags.

use clap::Parser;
use std::path::PathBuf;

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
    /// Directory for persistent session state (XDG_CACHE_HOME or ~/.cache).
    pub data_dir: PathBuf,
}

/// Resolve the default data directory using XDG conventions:
/// `$XDG_CACHE_HOME/flaresolverr-rs` or `~/.cache/flaresolverr-rs`.
fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("flaresolverr-rs");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".cache").join("flaresolverr-rs")
}

/// Resolve the default profile path using XDG conventions:
/// `$XDG_CONFIG_HOME/flaresolverr-rs/profile.json` or
/// `~/.config/flaresolverr-rs/profile.json`.
fn default_profile_path() -> String {
    let base = if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            PathBuf::from(xdg)
        } else {
            default_config_home()
        }
    } else {
        default_config_home()
    };
    base.join("flaresolverr-rs")
        .join("profile.json")
        .to_string_lossy()
        .to_string()
}

/// Fallback: `~/.config`.
fn default_config_home() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config")
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0".to_string(),
            port: 8191,
            profile: std::env::var("CFSOLVE_PROFILE").unwrap_or_else(|_| default_profile_path()),
            request_timeout_ms: crate::api::DEFAULT_MAX_TIMEOUT_MS,
            proxy: None,
            log_level: "info".to_string(),
            strict_content_type: true,
            data_dir: default_data_dir(),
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
    /// Path to the cfsolve fingerprint profile JSON (default: XDG_CONFIG_HOME/flaresolverr-rs/profile.json)
    #[arg(long, env = "CFSOLVE_PROFILE")]
    pub profile: Option<String>,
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
    /// Directory for persistent session state (default: XDG_CACHE_HOME/flaresolverr-rs or ~/.cache/flaresolverr-rs)
    #[arg(long, env = "DATA_DIR")]
    pub data_dir: Option<PathBuf>,
}

impl Config {
    /// Build a `Config` from CLI args (which themselves accept env vars).
    pub fn from_cli(cli: &Cli) -> Self {
        Self {
            bind_addr: cli.bind_addr.clone(),
            port: cli.port,
            profile: cli.profile.clone().unwrap_or_else(default_profile_path),
            request_timeout_ms: cli.request_timeout_ms,
            proxy: cli.proxy.clone(),
            log_level: cli.log_level.clone(),
            strict_content_type: !cli.no_strict_content_type,
            data_dir: cli.data_dir.clone().unwrap_or_else(default_data_dir),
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
        assert!(c.data_dir.ends_with("flaresolverr-rs"));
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

    #[test]
    fn default_profile_uses_xdg_config() {
        // When XDG_CONFIG_HOME is set, the profile should use it.
        // SAFETY: tests are single-threaded; no other code reads this env var concurrently.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", "/tmp/test-xdg-config") };
        let p = default_profile_path();
        assert_eq!(p, "/tmp/test-xdg-config/flaresolverr-rs/profile.json");
        unsafe { std::env::remove_var("XDG_CONFIG_HOME") };
    }

    #[test]
    fn default_data_dir_uses_xdg_cache() {
        // SAFETY: tests are single-threaded; no other code reads this env var concurrently.
        unsafe { std::env::set_var("XDG_CACHE_HOME", "/tmp/test-xdg-cache") };
        let d = default_data_dir();
        assert_eq!(d, PathBuf::from("/tmp/test-xdg-cache/flaresolverr-rs"));
        unsafe { std::env::remove_var("XDG_CACHE_HOME") };
    }
}
