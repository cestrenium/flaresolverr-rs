# Implementation Plan

## Objective

Implement a Rust application that recreates the FlareSolverr API while using
`cfsolve` as its challenge-solving backend instead of a real browser.

## Phases

### Phase 1 — Inspect ✅

- [x] Authenticate GitHub CLI with the recovered PAT (token never printed).
- [x] Inspect target repo `cestrenium/flaresolverr-rs`: private, default
  branch `main`, single commit containing only `LICENSE`.
- [x] No existing CI workflows, no `development-docs` branch.
- [x] Research `cfsolve`: Rust 1.98.0, edition 2024, async (tokio),
  `Browser::read/clear/clear_fetched/solve`, profile JSON, `Options{proxy,sink}`,
  no per-request timeout (hardcoded 30s/req), `Send+Sync` not `Clone`.
- [x] Research `flaresolverr-go`: endpoints `POST /v1` (+`POST /`), `GET /health`;
  commands `request.get/post`, `sessions.create/list/destroy/keepalive`;
  timestamps int64 ms; HTTP 200 for application errors.
- [x] Verify `cfsolve` builds in the sandbox (cmake + libclang via pip; BoringSSL
  compiles; `cargo check --lib` passes in ~1m15s).
- [x] Establish `development-docs` orphan branch.

### Phase 2 — Implement ✅

- [x] Cargo project: `cfsolve` path dep (`../cfsolve`, `default-features=false`),
  `[patch.crates-io]` for `btls-sys`/`wreq`/`http2`, `rust-toolchain.toml` pin
  `1.98.0`. (commit `bba3bcf`)
- [x] Module layout: `config`, `api` (types/serde), `error`, `backend`
  (`Solver` trait + cfsolve impl), `session`, `dispatch`, `server`, `main`.
- [x] HTTP server (axum): `GET /`, `GET /health`, `POST /v1`.
- [x] Command dispatch: `request.get`, `request.post`, `sessions.create`,
  `sessions.list`, `sessions.destroy`.
- [x] cfsolve integration: load profile once (`Arc<Browser>`), per-request
  `Options` (proxy), call `solve`, map `Outcome`/`Clearance` to API response.
  Map `Error` variants to meaningful API messages.
- [x] Session registry: `DashMap`, TTL, cookie store (extracted from
  `Clearance.cookies`), UUID ID generation.
- [x] Configuration: env vars + CLI flags; bind addr, port 8191, profile path,
  timeout, proxy, log level.

### Phase 3 — Verify ✅

- [x] `cargo fmt --all -- --check` — passes.
- [x] `cargo clippy --all-targets -- -D warnings` — passes.
- [x] `cargo test` — 47/47 pass (30 unit + 17 integration).
- [x] `cargo build --release` — 80 MB binary, runs correctly.
- [x] Live Cloudflare test against `https://nopecha.com/captcha/cloudflare` —
  **PASSED** (34.26s, challenge cleared, cf_clearance cookie returned).

### Phase 4 — Automate ✅

- [x] CI workflow (`.github/workflows/ci.yml`): fmt, clippy, test, build, live
  test job. (commit `c9bdd71`)
- [x] Release workflow (`.github/workflows/release.yml`): `workflow_dispatch`,
  version `v0.x.x`, draft release with checksums. (commit `c9bdd71`)

### Phase 5 — Finalize ✅

- [x] README on `main` with full docs. (commit `c9bdd71`)
- [x] Push `development-docs` updates. (this commit)
- [x] Verified no secrets committed.

## Key implementation decisions

1. **API shape**: Follow the original Python FlareSolverr + Go reference. `GET /`
   returns `{msg, version, userAgent}` (Python behavior — friendlier than the Go
   reference which returns "Method not allowed"). `GET /health` returns a rich
   object. `POST /v1` is the main command endpoint.
2. **Sessions**: cfsolve has **no persistent browser context** between solves.
   Each solve gets its own cookie jar. Sessions are therefore implemented as
   **cookie stores**: a session holds the cookies extracted from the most recent
   `Clearance` (including `cf_clearance`). This is the closest accurate
   behavior; it is documented as a limitation. Cookies cannot be injected back
   into a new cfsolve solve via the public API, so a `request.get` on an existing
   session re-solves and returns the fresh cookies.
3. **Version**: `v0.1.0` initial. Reported in every response's `version` field.
4. **HTTP 200 for application errors**: matches FlareSolverr client
   compatibility (status in JSON body). 415 for wrong content-type, 405 for wrong
   method on `/v1`.
5. **Async**: tokio multi-thread runtime. `axum` for HTTP (typed, async, tower
   middleware). `Browser` shared via `Arc`.
6. **maxTimeout**: accepted and clamped (default 60000ms, max 600000ms). Used as
   a `tokio::time::timeout` around the cfsolve call (cfsolve itself has a
   hardcoded 30s/req internally, so the outer timeout is a safety net).
