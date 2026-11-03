# flaresolverr-rs

A [FlareSolverr](https://github.com/FlareSolverr/FlareSolverr)-compatible API
server written in Rust, backed by [cfsolve](https://github.com/chris124567/cfsolve)
for Cloudflare challenge solving — **no real browser, no WebDriver, no
Chrome/Chromium**.

## Overview

`flaresolverr-rs` exposes the same HTTP API as FlareSolverr, so existing
clients (e.g. Prowlarr, Jackett, FlareSolverr clients) can use it as a drop-in
replacement. Instead of driving a headless browser, it delegates challenge
solving to `cfsolve`, a pure-native Rust library that replays a captured
browser's TLS/HTTP fingerprint and challenge-response VM.

### Supported endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Service information (`{msg, version, userAgent}`) |
| `GET` | `/health` | Health check |
| `POST` | `/v1` | Main command endpoint (JSON) |

`POST /` is also accepted as a legacy alias.

### Supported commands

- `request.get` — solve a Cloudflare challenge on a URL via GET
- `request.post` — solve via POST (limited; cfsolve navigates via GET)
- `sessions.create` — create a session (auto-generates a UUID if `session` is omitted)
- `sessions.list` — list active session IDs
- `sessions.destroy` — destroy a session by ID

## Installation

### Prerequisites

- **Rust 1.98.0** (pinned via `rust-toolchain.toml`; rustup auto-installs it)
- **cmake** — builds BoringSSL (vendored in `vendor/btls-sys`)
- **C/C++ compiler** (`gcc`/`g++`)
- **libclang** — `bindgen` runtime for BoringSSL FFI bindings
- **git** — BoringSSL source patching
- **cfsolve** cloned as a sibling directory (`../cfsolve`) — provides the
  solver crate source and fingerprint profiles. The *patched* dependencies
  (wreq, btls-sys, http2) are already bundled in this repo's `vendor/`
  directory, so no separate vendor checkout is needed.

No system OpenSSL or Chromium is required.

### Build

```bash
# Clone both repositories side by side
git clone https://github.com/cestrenium/flaresolverr-rs.git
git clone https://github.com/chris124567/cfsolve.git

cd flaresolverr-rs

# Set up build environment (libclang for bindgen)
export LIBCLANG_PATH="$(python3 -c 'import clang,os;print(os.path.join(os.path.dirname(clang.__file__),"native"))' 2>/dev/null || echo /usr/lib/llvm-14/lib)"
# On Ubuntu: sudo apt-get install -y cmake libclang-dev clang git

cargo build --release

./target/release/flaresolverr-rs
```

The first build compiles BoringSSL from source and takes several minutes.
Subsequent builds are cached.

## Configuration

All options can be set via CLI flags or environment variables:

| Flag | Env var | Default | Description |
| --- | --- | --- | --- |
| `--bind-addr` | `BIND_ADDR` | `0.0.0.0` | HTTP bind address |
| `--port` | `PORT` | `8191` | HTTP port |
| `--profile` | `CFSOLVE_PROFILE` | `../cfsolve/profiles/safari-26-ios.json` | cfsolve fingerprint profile |
| `--request-timeout-ms` | `REQUEST_TIMEOUT_MS` | `60000` | Default per-request timeout |
| `--proxy` | `PROXY` | (none) | Outbound proxy (http/https/socks5/socks5h) |
| `--log-level` | `LOG_LEVEL` | `info` | Log verbosity |
| `--no-strict-content-type` | `STRICT_CONTENT_TYPE_FALSE` | (false) | Disable strict Content-Type checking |

### Fingerprint profile

cfsolve uses a JSON fingerprint profile that describes a real browser's TLS
fingerprint, HTTP/2 settings, and challenge-response answers. The shipped
profile is `profiles/safari-26-ios.json` (Safari on iOS). The profile and its
sibling answer directory must travel together.

**Important:** `cf_clearance` cookies are bound to the IP and User-Agent that
produced them. If your server's egress IP differs from where the profile was
captured, the clearance cookie will not validate. Use `--proxy` to route through
the expected IP.

## Usage

### Start the server

```bash
cargo build --release
./target/release/flaresolverr-rs --profile ../cfsolve/profiles/safari-26-ios.json
```

### Example: solve a Cloudflare challenge

```bash
curl -s http://localhost:8191/v1 \
  -H "Content-Type: application/json" \
  -d '{
    "cmd": "request.get",
    "url": "https://nopecha.com/captcha/cloudflare",
    "maxTimeout": 60000
  }' | jq .
```

Response:

```json
{
  "status": "ok",
  "message": "Challenge solved successfully",
  "startTimestamp": 1700000000000,
  "endTimestamp": 1700000005000,
  "version": "v0.1.0",
  "solution": {
    "url": "https://example.com/",
    "status": 200,
    "response": "<html>...</html>",
    "cookies": [
      {
        "name": "cf_clearance",
        "value": "...",
        "domain": ".example.com",
        "path": "/",
        "expires": 1704153600.0,
        "httpOnly": true,
        "secure": true,
        "sameSite": "None"
      }
    ],
    "userAgent": "Mozilla/5.0 ..."
  }
}
```

### Example: session management

```bash
# Create a session
curl -s http://localhost:8191/v1 \
  -H "Content-Type: application/json" \
  -d '{"cmd": "sessions.create", "session": "my-session"}'

# List sessions
curl -s http://localhost:8191/v1 \
  -H "Content-Type: application/json" \
  -d '{"cmd": "sessions.list"}'

# Destroy a session
curl -s http://localhost:8191/v1 \
  -H "Content-Type: application/json" \
  -d '{"cmd": "sessions.destroy", "session": "my-session"}'
```

## Session management behavior

cfsolve does **not** provide a persistent browser context between solves —
each solve gets its own cookie jar. Therefore FlareSolverr "sessions" here are
**cookie stores**: a session holds the cookies extracted from the most recent
solve (including `cf_clearance`). Sessions have a TTL (default 30 minutes,
configurable via `session_ttl_minutes`). Cookies cannot be injected back into a
new cfsolve solve via the public API.

## Known limitations

- **No JavaScript execution** beyond cfsolve's challenge-solving VM.
- **No screenshots, browser tabs, local/session storage** — these browser-specific
  features are not available without a real browser.
- **No persistent browser session** — cfsolve gives each solve a fresh cookie jar.
- **No custom `userAgent` override** — the profile's UA is used by cfsolve.
- **No `executeJs`, `returnScreenshot`, `download`, `waitInSeconds`** — these
  return an explicit "unsupported operation" error.
- **`request.post`**: cfsolve's `solve`/`clear` navigate via GET; POST-body
  challenge solving is best-effort.
- **IP + UA binding**: `cf_clearance` is bound to the IP/UA that produced it.

## Testing

### Unit + local integration tests

```bash
cargo test
```

This runs 30 unit tests and 17 local API integration tests against a mock
solver (no network, no cfsolve).

### Live Cloudflare integration test

```bash
cargo test --test live_cloudflare --features live-test -- --ignored --nocapture
```

This boots the server with the real cfsolve backend and tests against
`https://nopecha.com/captcha/cloudflare`. Requires the cfsolve profile to be
available. The test verifies a structurally valid FlareSolverr response and
checks that the backend completes within the configured timeout.

## GitHub Actions

- **CI** (`.github/workflows/ci.yml`): runs on push/PR to `main` and on
  `workflow_dispatch`. Stages: format check, clippy (`-D warnings`), unit +
  integration tests, release build, and an optional live Cloudflare test job.
- **Release** (`.github/workflows/release.yml`): creates a **draft** GitHub
  Release after all CI checks pass. Supports `workflow_dispatch` with optional
  version input. Artifacts include the release binary, tarball, and SHA-256
  checksums.

### Versioning

Versions follow `v0.x.x` (Semantic Versioning with major=0 during initial
development). The version is consistent across:
- Cargo package version
- Git tags
- GitHub draft releases
- Release artifact names
- The `version` field in API responses

## Development documentation

Detailed development notes (architecture, API spec, backend integration
details, testing strategy) are maintained on the `development-docs` branch,
which is separate from `main` and contains no application source code.

## License

MIT
