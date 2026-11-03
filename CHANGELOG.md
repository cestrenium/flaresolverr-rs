# Changelog

All notable development milestones for `flaresolverr-rs`. Dates are UTC.

## [Unreleased]

### Phase 1 — Inspect (completed)

- **2026-11-03**: Authenticated GitHub CLI with the recovered PAT. Token decoded
  in-memory via the reverse → ROT13 → base64 pipeline; never printed, never
  written to disk. Confirmed account `ancientcatz`.
- **2026-11-03**: Inspected target repo `cestrenium/flaresolverr-rs`. Private,
  default branch `main`, single commit `3f6c5f6` containing only `LICENSE`. No
  CI workflows. No `development-docs` branch.
- **2026-11-03**: Researched `cfsolve` (default branch `master`, commit
  `034bd6e`). Key findings captured in `BACKEND.md`: Rust 1.98.0, edition 2024,
  async tokio, `Browser::read/clear/clear_fetched/solve`, `Options{proxy,sink}`,
  no per-request timeout (hardcoded 30s), `Send+Sync` not `Clone`, profile JSON
  + sibling answer files, `[patch.crates-io]` mandatory for `btls-sys`/`wreq`/
  `http2`.
- **2026-11-03**: Researched `flaresolverr-go` (latest `0833ad6`, version
  `0.11.1`). Key findings captured in `API.md`: endpoints, request/response
  schemas, commands, session semantics, timestamps int64 ms, HTTP 200 for
  application errors.
- **2026-11-03**: Verified `cfsolve` builds in the sandbox. Installed `cmake`
  and `libclang` via pip; set `LIBCLANG_PATH` and `BINDGEN_EXTRA_CLANG_ARGS`
  (gcc builtin-include path for `stddef.h`). `cargo check --lib` for cfsolve
  passes (~1m15s, BoringSSL compiled from vendored source).
- **2026-11-03**: Created `development-docs` orphan branch (`git switch --orphan
  development-docs`); confirmed blank (no inherited source code). Pushed to
  origin.

### Phase 2 — Implement (in progress)

- (pending) Cargo project scaffold + cfsolve path dependency + patch block.
- (pending) HTTP API + command dispatch + cfsolve backend + sessions + config.
- (pending) Unit + integration + live tests.

### Phase 3–5

- (pending) Verify, automate CI/release, finalize README + docs.
