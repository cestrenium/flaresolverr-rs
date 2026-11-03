# Architecture

## Overview

`flaresolverr-rs` is an async Rust HTTP server that exposes a
FlareSolverr-compatible JSON API. Challenge solving is delegated to the
`cfsolve` crate (native Rust, no real browser).

```
                 ┌─────────────────────────────────────────────┐
 HTTP client ──► │  axum HTTP server (port 8191)               │
                 │   GET /        GET /health   POST /v1       │
                 └───────────────┬─────────────────────────────┘
                                 │
                          ┌──────▼──────┐
                          │  dispatch   │  validates Request, routes cmd
                          └──────┬──────┘
                                 │
            ┌────────────────────┼─────────────────────┐
            ▼                    ▼                     ▼
     ┌─────────────┐    ┌────────────────┐    ┌──────────────────┐
     │  session    │    │   backend      │    │   config         │
     │  registry   │    │  (Solver trait)│    │  (env + CLI)     │
     │  DashMap    │    │  cfsolve impl │    │                  │
     └─────────────┘    └───────┬────────┘    └──────────────────┘
                                │
                         ┌──────▼──────┐
                         │  cfsolve     │  Arc<Browser> shared
                         │  Browser     │  per-solve cookie jar
                         └─────────────┘
```

## Modules

| Module | Responsibility |
| --- | --- |
| `main` | CLI parsing, config load, `Browser::read` once, spawn server. |
| `config` | `Config` struct from env vars + CLI flags. Bind addr, port (8191), profile path, request timeout, proxy, log level. |
| `server` | axum router: `GET /`, `GET /health`, `POST /v1`. App state shared via `axum::State`. |
| `api` | `Request`/`Response`/`Solution`/`Cookie` types with serde. Validation. Timestamp helpers (Unix ms). |
| `error` | `ApiError` → HTTP status + JSON `status:"error"`. Conversion from `cfsolve::Error`. |
| `backend` | `Solver` trait (async) + `CfsolveSolver` impl wrapping `Arc<cfsolve::Browser>`. Maps `Outcome`/`Clearance` → `Solution`. |
| `session` | `SessionRegistry` (`DashMap<SessionId, SessionEntry>`), TTL expiry, cookie store. Session create/list/destroy. |
| `dispatch` | `handle_command(req, state) -> Response`. Routes `cmd` to session or backend operations. |

## Concurrency model

- `cfsolve::Browser` is `Send + Sync` (not `Clone`). Shared via `Arc<Browser>`.
  All solver methods take `&self`, so no `Mutex` needed for the browser itself.
- `SessionRegistry` uses `DashMap` for concurrent access. Each `SessionEntry`
  holds an `RwLock` over its cookie store so concurrent reads don't block.
- The HTTP server is fully async (tokio multi-thread). Each request handler is
  `Send`-safe.

## Request lifecycle (`request.get` / `request.post`)

1. Deserialize + validate `Request`.
2. If `session` present, look it up; error if unknown/expired.
3. Build `cfsolve::Options { proxy, sink: None }`.
4. Call `browser.solve(&url, &options)` wrapped in `tokio::time::timeout`.
5. Map `Outcome`:
   - `Outcome::Cleared(clearance)` → extract `cf_clearance`, `cookies`,
     `page` (url/status/html).
   - `Outcome::Token(_)` → Turnstile token (reported in `solution.turnstile_token`).
6. If session present, store extracted cookies into the session entry.
7. Build `Response { status:"ok", solution, ... }`.

## Error handling

- `cfsolve::Error` variants map to FlareSolverr-compatible messages:
  - `NotChallenged` → page had no challenge; return the page as-is (status ok,
    solution with the fetched content). *(No challenge to clear.)*
  - `Blocked{status}` → `"Unable to connect to target"` / blocked.
  - `Challenged{status}` → returned from `solve_turnstile` when the page is a
    challenge page; retry as `clear`.
  - `Network` → `"Request timed out"` / `"Unable to connect to target"`.
  - `Rejected{stage,..}` / `Unsupported` → `"Challenge could not be solved"`.
  - `Config` → startup failure (not a request error).
- All application-level errors return HTTP 200 with `status:"error"` in the body,
  matching FlareSolverr client expectations.

## What is NOT supported (honest limitations)

- No JavaScript execution beyond cfsolve's challenge-solving VM.
- No screenshots, browser tabs, local/session storage.
- No persistent browser session between requests (cfsolve gives each solve a
  fresh cookie jar). Sessions store cookies for client retrieval only.
- No custom `userAgent` override (the profile's UA is used by cfsolve; cf_clearance
  is IP+UA bound).
- No `executeJs`, `returnScreenshot`, `download`, `waitInSeconds`, `browserFlags`.
  These are reported as unsupported errors if requested.
