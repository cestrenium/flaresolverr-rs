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

### Phase 2 — Implement (in progress)

- [ ] Cargo project: `cfsolve` path dep (`../cfsolve`, `default-features=false`),
  `[patch.crates-io]` for `btls-sys`/`wreq`/`http2`, `rust-toolchain.toml` pin
  `1.98.0`.
- [ ] Module layout: `config`, `api` (types/serde), `error`, `backend`
  (`Solver` trait + cfsolve impl), `session`, `dispatch`, `server`, `main`.
- [ ] HTTP server (axum): `GET /`, `GET /health`, `POST /v1`.
- [ ] Command dispatch: `request.get`, `request.post`, `sessions.create`,
  `sessions.list`, `sessions.destroy`.
- [ ] cfsolve integration: load profile once (`Arc<Browser>`), per-request
  `Options` (proxy), call `solve`/`clear`, map `Outcome`/`Clearance` to API
  response. Map `Error` variants to meaningful API messages.
- [ ] Session registry: `DashMap`/`HashMap`+`RwLock`, TTL, cookie store
  (extracted from `Clearance.cookies`), ID generation (UUID, since cfsolve has
  no persistent browser context — documented limitation).
- [ ] Configuration: env vars + CLI flags; bind addr, port 8191, profile path,
  timeout, proxy, log level.

### Phase 3 — Verify

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test` (unit + local API integration)
- [ ] `cargo build --release`
- [ ] Live Cloudflare test against `https://nopecha.com/captcha/cloudflare`.

### Phase 4 — Automate

- [ ] CI workflow (`.github/workflows/ci.yml`): fmt, clippy, test, build, optional
  live test job.
- [ ] Release workflow (`.github/workflows/release.yml`): `workflow_dispatch`,
  version `v0.x.x`, draft release with checksums.

### Phase 5 — Finalize

- [ ] README on `main` with full docs.
- [ ] Push `development-docs` updates.
- [ ] Verify no secrets committed.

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
