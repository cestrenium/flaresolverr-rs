# Testing

## Strategy

Tests are separated into three tiers, mirroring the implementation plan:

1. **Unit tests** (`#[cfg(test)]` modules in each source file) — pure logic,
   no network, no cfsolve. Run on every CI execution.
2. **Local API integration tests** (`tests/api_integration.rs`) — spin up the
   HTTP server on an ephemeral port against a **mock backend** and exercise
   the endpoints. Deterministic. Run on every CI execution.
3. **Live external integration test** (`tests/live_cloudflare.rs`) — uses the
   real `cfsolve` backend against `https://nopecha.com/captcha/cloudflare`.
   Gated behind a `live-test` Cargo feature / `--ignored` marker. A distinct CI
   job.

## Unit tests

| Area | What is tested |
| --- | --- |
| `api` | `Request` deserialization (all commands, optional fields, defaults). Validation errors (missing `cmd`, bad scheme, oversized `maxTimeout`, empty `postData`, too many cookies, bad session chars). `Response` serialization (success + error + session list). Timestamp formatting (int64 ms). |
| `dispatch` | Command routing (each cmd → correct handler). Unknown command → error. Missing required params → error. Unsupported-operation fields → error. |
| `error` | `cfsolve::Error` → `ApiError` mapping for every variant. HTTP status selection (200 vs 415 vs 405). |
| `session` | Create (auto-generated + explicit ID). Duplicate create (idempotent). List (empty + populated). Destroy (existing + unknown). TTL expiry (simulated). Concurrent ops (no deadlock). |
| `config` | Env var parsing. CLI flag parsing. Defaults (port 8191, timeout 60000). Invalid values → actionable error. |
| `backend` (mock) | `Solver` trait mock returns canned `Outcome`/`Clearance` → correct `Solution` mapping. |

## Local API integration tests

`tests/api_integration.rs` uses a mock `Solver` implementation and `axum`'s test
utilities (or a real bound socket). Verifies:

- `GET /` → 200, `{msg, version, userAgent}`.
- `GET /health` → 200, `status:"ok"`, version present.
- `POST /v1` with valid `request.get` → 200, `status:"ok"`, `solution` populated.
- `POST /v1` with valid `request.post` → 200.
- Invalid JSON → 200, `status:"error"`, `"Invalid JSON request"`.
- Missing `cmd` → 200, `status:"error"`.
- Unknown command → 200, `status:"error"`, `Unknown command`.
- Missing `url` for `request.get` → error.
- `sessions.create` (no session field) → auto-generates ID, `sessions:[id]`.
- `sessions.create` duplicate → `status:"ok"`, `"Session already exists."`.
- `sessions.list` → array of IDs.
- `sessions.destroy` unknown → error.
- `sessions.destroy` existing → ok.
- Wrong Content-Type → 415.
- Backend failure (mock returns error) → 200, `status:"error"`, server stays up.

## Live Cloudflare integration test

`tests/live_cloudflare.rs`:

1. Loads the configured profile (`CFSOLVE_PROFILE` env, default
   `../cfsolve/profiles/safari-26-ios.json`).
2. Boots the server with the real cfsolve backend.
3. Sends `request.get` to `https://nopecha.com/captcha/cloudflare`.
4. Asserts the response is a structurally valid FlareSolverr response
   (`status`, `version`, `solution` with `url`/`status`/`response`/`cookies`).
5. Asserts completion within `maxTimeout`.
6. Records diagnostics (status code, cookie count, body length) **without**
   logging sensitive cookie values.

Run with:
```bash
cargo test --test live_cloudflare --features live-test -- --ignored --nocapture
```

Marked `#[ignore]` by default so `cargo test` does not hit the network.
The CI `live-test` job runs it explicitly.

### Honest reporting

- A successful HTTP 200 from the target does **not** prove the challenge was
  solved. The test checks that cfsolve returned a `Clearance` (or a sensible
  outcome) — not merely that the server responded.
- If the target changes its challenge behavior or is unreachable, the test
  reports the exact failure. It is **never** silently converted to a pass.
- No clearance cookie, token, or response body is hardcoded.

## CI test stages

| Job | Runs | Gates |
| --- | --- | --- |
| `fmt` | `cargo fmt --all -- --check` | required |
| `clippy` | `cargo clippy --all-targets --all-features -- -D warnings` | required |
| `test` | `cargo test --all-targets` (unit + local integration, mock backend) | required |
| `build` | `cargo build --release` | required |
| `live-test` | `cargo test --test live_cloudflare --features live-test -- --ignored` | optional (allowed to fail separately; required for release) |

`continue-on-error` is **not** used to hide required failures.

## Known issues / caveats

- cfsolve's hardcoded 30s/req timeout means a live solve can exceed a short
  `maxTimeout`; the outer timeout will fire. Documented in BACKEND.md.
- `cf_clearance` is IP+UA bound; a solve from the CI runner's IP may not produce
  a cookie valid from another IP. This is a cfsolve/Cloudflare constraint, not a
  bug.
- `request.post`: cfsolve's `solve`/`clear` navigate via GET. True POST-body
  challenge solving is limited. We attempt `solve` on the URL and document that
  POST semantics are best-effort.

## Results log

### 2026-11-03 — All tests passing

**Unit tests**: 30/30 pass (api validation, dispatch routing, session create/list/
destroy/TTL/max, config defaults, backend helpers).

**Local API integration tests**: 17/17 pass (GET /, GET /health, POST /v1 with
all commands, invalid JSON, missing params, unknown command, wrong content-type,
session lifecycle, backend failure resilience, legacy POST /).

**Clippy**: 0 warnings in our code (`cargo clippy --all-targets -- -D warnings`
passes). 5 pre-existing warnings in vendored `btls-sys` (unrelated to our code).

**Format**: `cargo fmt --all -- --check` passes.

**Release build**: `cargo build --release` produces an 80 MB binary. Verified
`--help` and `--version` output. Binary runs correctly.

### 2026-11-03 — Live Cloudflare test PASSED

- **Target**: `https://nopecha.com/captcha/cloudflare`
- **Profile**: `../cfsolve/profiles/safari-26-ios.json` (Safari iOS 26.2)
- **Backend UA**: `Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X)
  AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.6.2 Mobile/15E148
  Safari/604.1`
- **Duration**: 34.26s
- **HTTP status**: 200 OK
- **JSON status**: `"ok"`
- **Message**: `"Challenge solved successfully"`
- **Solution**: url=`https://nopecha.com/captcha` (challenge cleared, redirect
  followed), cookies=1 (`cf_clearance`), body_len=142,003 bytes
- **Conclusion**: The challenge was cleared by cfsolve. The response is a
  structurally valid FlareSolverr-compatible response. No hardcoded tokens or
  cookies were used.
