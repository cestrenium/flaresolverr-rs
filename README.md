# flaresolverr-rs — Development Documentation

This branch (`development-docs`) is a **dedicated documentation branch** for the
`cestrenium/flaresolverr-rs` repository. It is an **orphan branch**: it contains
**no application source code**, only development notes, implementation plans,
architecture records, and integration findings.

## Purpose

Sandbox workspaces are ephemeral. To prevent loss of implementation context
between sessions, all important development documentation is committed here.

The actual application source code lives on the `main` branch.

## Branch policy

- `main` — application source code, tests, CI workflows, README.
- `development-docs` — this branch. **Never merged into `main`.**
- The two branches are independent. `development-docs` has no shared history
  with `main` (created via `git switch --orphan`).

## Documentation index

| File | Contents |
| --- | --- |
| `README.md` | This file — overview and status. |
| `PLAN.md` | Implementation roadmap and task tracking. |
| `ARCHITECTURE.md` | Application architecture and module responsibilities. |
| `API.md` | FlareSolverr-compatible API specification implemented here. |
| `BACKEND.md` | `cfsolve` integration details, limitations, build requirements. |
| `TESTING.md` | Test strategy, procedures, results, known issues. |
| `CHANGELOG.md` | Development progress and notable changes. |

## Current status

See `PLAN.md` for the live task list and `CHANGELOG.md` for progress.

## Quick context (for a new session)

- **Goal**: implement a FlareSolverr-compatible HTTP API in Rust that uses
  `cfsolve` (no real browser) as its Cloudflare challenge-solving backend.
- **Target repo**: `git@github.com:cestrenium/flaresolverr-rs.git` (default
  branch `main`).
- **Backend**: https://github.com/chris124567/cfsolve (default branch `master`,
  Rust 1.98.0, edition 2024, BoringSSL built from vendored source).
- **API reference**: https://github.com/Rorqualx/flaresolverr-go and the
  original https://github.com/FlareSolverr/FlareSolverr.
- **Live test target**: `https://nopecha.com/captcha/cloudflare`.
- **Build deps**: `cmake`, a C/C++ compiler (`gcc`/`g++`), `libclang` (for
  `bindgen` runtime), `git`. No system OpenSSL needed (BoringSSL is vendored).
- **How to build locally** (requires `cfsolve` cloned as a sibling directory
  `../cfsolve`):
  ```bash
  export LIBCLANG_PATH="$(python3 -c 'import clang,os;print(os.path.join(os.path.dirname(clang.__file__),"native"))')"
  export BINDGEN_EXTRA_CLANG_ARGS="-I/usr/lib/gcc/x86_64-linux-gnu/14/include -I/usr/local/include -I/usr/include/x86_64-linux-gnu -I/usr/include"
  cargo build --release
  ```
