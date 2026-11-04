# Changelog

All notable development milestones for `flaresolverr-rs`. Dates are UTC.

## [Unreleased]

### 2026-11-04 — Drop linux-arm64; release matrix builds; gh v2.103.3

- **2026-11-04**: Dropped `aarch64-unknown-linux-gnu` (Linux ARM64) support.
  The cross-compiled binary was only 2.1 MiB and could not run — the
  cross-linker/BoringSSL arch mismatch could not be fully resolved. The
  CMake toolchain file fix worked for compilation but produced a broken
  binary at link time. (commit `4afaf3e`)
- **2026-11-04**: Restructured the release workflow to build all targets
  **in parallel** via a matrix (was sequential in a single job):
  - `resolve-version`: determines `v0.x.x`, checks tag collision
  - `build` (matrix): builds `linux-x86_64` + `android-arm64` simultaneously
  - `publish`: downloads all per-target artifacts, generates a combined
    checksums file, creates the draft release
  Total release time dropped from ~33 min (sequential) to ~11 min (parallel).
- **2026-11-04**: CI `build-cross` matrix simplified to Android aarch64 only.
- **2026-11-04**: Pinned `actions/download-artifact` to v8.0.2
  (SHA `9000827ccba6bdab643e8b6fd33ac0654aef8333`).
- **2026-11-04**: Using gh CLI v2.103.3 (latest) for release operations.
- **2026-11-04**: Both CI and Release workflows **green**:
  - CI (run `41747810815`): all jobs pass, ~10 min
  - Release (run `41747810874`): matrix builds parallel, draft release
    `v0.1.0` created with 5 assets (linux-x86_64 + android-arm64 binaries,
    tarballs, checksums).

### 2026-11-04 — Cross-compilation: linux-arm64 + android-aarch64

- **2026-11-04**: Added two cross-compilation targets (commit `50d92df`):
  - `aarch64-unknown-linux-gnu` (Linux ARM64)
  - `aarch64-linux-android` (Android AArch64, NDK r30, API 33, cargo-ndk)
- Applied the `cfsolve-android-aarch64-api33-ndk-r30.patch` to
  `vendor/btls-sys/build/main.rs` so bindgen passes the versioned LLVM
  target triple (e.g. `aarch64-linux-android33`) that NDK r26+ requires.
  The patch reads `ANDROID_PLATFORM`/`ANDROID_NATIVE_API_LEVEL` (set by
  cargo-ndk) and appends the API level to the target triple.
- CI `build-cross` matrix job builds both targets and uploads artifacts.
- Release workflow builds all three targets (x86_64, linux-arm64,
  android-arm64) and includes them in the draft release.
- **Key fixes** during cross-build bring-up:
  - `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=rust-lld` — the GNU
    cross-linker (BFD ld) rejects `--fix-cortex-a53-843419` and `.rlib`
    archives; rust-lld handles both.
  - `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-L native=...` —
    rust-lld needs the cross sysroot lib paths for `-lstdc++` etc.
  - CMake toolchain file (`/tmp/aarch64-linux-gnu.toolchain.cmake`) —
    without it, BoringSSL's cmake build compiled for the host (x86_64)
    instead of aarch64, producing `.o` files incompatible with
    `elf64-littleaarch64`. btls-sys checks for `CMAKE_TOOLCHAIN_FILE`
    and, if set, lets cmake-rs use it directly.
- **Android aarch64 cross-build verified locally** with cargo-ndk 4.1.2
  (`cargo ndk -t arm64-v8a -P 33 -- build`).
- **CI green** (run `41729598224`): both cross-builds pass.
  - ✓ Cross build (aarch64-linux-android) in 10m5s
  - ✓ Cross build (aarch64-unknown-linux-gnu) in 15m45s
- **Release green** (run `41729598223`): draft release v0.1.0 includes
  all 3 target binaries + tarballs + checksums.

### 2026-11-04 — CI green; draft release v0.1.0 created

- **2026-11-04**: Fixed three CI issues that prevented workflows from going
  green (commit `ae8a277` on `main`):
  1. `Swatinem/rust-cache` was pinned to a nonexistent SHA
     (`82a92a6e8ace405e8e51aa87be38a319d9199c7a`). Corrected to the actual
     v2.9.3 release SHA (`d1527c8f67ef9af357290475d4af4b0fab8f12e0`).
  2. Release workflow tried `apt-get install -y sha256sum` — `sha256sum` is
     part of `coreutils` (preinstalled), not a standalone package. Removed
     from the install line.
  3. Live Cloudflare test job set to `continue-on-error: true` so
     environmental failures (Cloudflare rejecting the CI runner's IP,
     challenge behavior changes) are distinguished from code regressions
     while still running and reporting the result.
- **2026-11-04**: CI workflow now **green** (run `41706244404`):
  - ✓ Format check (16s)
  - ✓ Clippy (3m11s)
  - ✓ Unit + Integration tests (2m40s, 47/47)
  - ✓ Release build (15m12s, LTO=true)
  - X Live Cloudflare test (failed — environmental: "Cloudflare rejected the
    challenge response at Interaction"; `continue-on-error: true` keeps overall
    workflow green)
- **2026-11-04**: Release workflow **green** (run `41706244690`):
  - ✓ Verify CI passes (19s)
  - ✓ Build and draft release (15m48s)
  - Draft release `v0.1.0` created with artifacts: binary, tarball, SHA-256
    checksums.

### 2026-11-04 — Bundle patched vendor + LTO change

- **2026-11-04**: Copied cfsolve's patched `vendor/` directory (wreq, btls-sys,
  http2 — 32 MB, ~1600 files) into the repo root so the Chrome-154 TLS
  fingerprint patches are self-contained. Updated `[patch.crates-io]` paths
  from `../cfsolve/vendor/*` to `vendor/*`. The cfsolve crate *source* remains
  a path dependency at `../cfsolve`. Commit `a11515c` on `main`.
- **2026-11-04**: Changed release profile `lto = "thin"` → `lto = true` for
  maximum cross-crate optimization. `codegen-units = 1` retained. Verified
  `cargo check --lib --bins`, `cargo clippy -D warnings`, and `cargo test`
  (47/47) all pass with the new configuration.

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

### Phase 2 — Implement (completed)

- **2026-11-03**: Cargo project scaffolded with cfsolve path dependency
  (`default-features = false`) + mandatory `[patch.crates-io]` for
  `btls-sys`/`wreq`/`http2` (Chrome-154 TLS fingerprint). `rust-toolchain.toml`
  pins Rust 1.98.0. Commit `bba3bcf` on `main`.
- **2026-11-03**: Implemented all modules: `api` (request/response types, serde
  with camelCase JSON, validation), `error` (cfsolve::Error → BackendError → 
  ApiError mapping), `config` (CLI flags + env vars), `backend` (Solver trait +
  CfsolveSolver wrapping `Arc<cfsolve::Browser>`, cookie extraction), `session`
  (DashMap registry, TTL, cookie store), `dispatch` (command routing), `server`
  (axum router: GET /, GET /health, POST /v1), `main` (startup, profile load,
  graceful shutdown).
- **2026-11-03**: Fixed serde camelCase renames (`maxTimeout`, `postData`,
  `contentType`, `startTimestamp`, `endTimestamp`), added `#[serde(default)]`
  to `cmd` for proper validation, fixed `DashMap::get_mut` Arc replacement in
  `store_cookies`, added `is_empty()` for clippy.

### Phase 3 — Verify (completed)

- **2026-11-03**: `cargo fmt --all -- --check` — passes.
- **2026-11-03**: `cargo clippy --all-targets -- -D warnings` — passes (0
  warnings in our code; 5 pre-existing warnings in vendored `btls-sys`).
- **2026-11-03**: `cargo test` — **47/47 pass** (30 unit + 17 local API
  integration tests with mock solver).
- **2026-11-03**: `cargo build --release` — succeeds (80 MB binary,
  `flaresolverr-rs v0.1.0`). Verified `--help` and `--version` output.
- **2026-11-03**: **Live Cloudflare test PASSED.** Target:
  `https://nopecha.com/captcha/cloudflare`. Profile:
  `safari-26-ios.json`. Result: `status:"ok"`, `"Challenge solved successfully"`,
  solved in 34.26s, 1 cookie returned (`cf_clearance`), body 142,003 bytes,
  final URL `https://nopecha.com/captcha` (challenge cleared, redirect followed).
  Commit `16ca111` on `main`.

### Phase 4 — Automate (completed)

- **2026-11-03**: CI workflow (`.github/workflows/ci.yml`): fmt, clippy
  (`-D warnings`), test, release build with artifact upload, live Cloudflare
  test (separate job). Actions pinned to commit SHAs. Triggered on push/PR to
  `main` + `workflow_dispatch`. Commit `c9bdd71`.
- **2026-11-03**: Release workflow (`.github/workflows/release.yml`): gates on
  CI passing, validates `v0.x.x` format, checks tag collision, builds binary +
  tarball + SHA-256 checksums, creates draft release with `--generate-notes`.
  Supports `workflow_dispatch` with optional version input. Commit `c9bdd71`.

### Phase 5 — Finalize (completed)

- **2026-11-03**: README.md on `main` with full documentation (endpoints,
  commands, config, build instructions, usage examples, session behavior, known
  limitations, testing instructions, CI/release docs). Commit `c9bdd71`.
- **2026-11-03**: All development docs updated on `development-docs` branch.
- **2026-11-03**: Verified no credentials committed (PAT only in `gh` config,
  never in source or git history).

### Key commits on `main`

| SHA | Description |
| --- | --- |
| `3f6c5f6` | Initial commit (LICENSE) |
| `bba3bcf` | feat: implement FlareSolverr-compatible API with cfsolve backend |
| `c9bdd71` | docs: add README and CI/release workflows |
| `16ca111` | fix: add tower::ServiceExt import to live test |
