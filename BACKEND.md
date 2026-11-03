# cfsolve Backend Integration

Source: https://github.com/chris124567/cfsolve (default branch `master`).

## Why cfsolve

`cfsolve` solves Cloudflare Turnstile widgets and clears Cloudflare interstitial
challenge pages **without a real browser**. It is a pure-native Rust library
that replays the TLS/HTTP fingerprint and challenge-response VM of a captured
browser profile. This satisfies the hard requirement: **no browser, no
WebDriver, no Chrome/Chromium**.

## Dependency setup

`cfsolve` is **not on crates.io**. It must be a path or git dependency. We use a
**path dependency** to a sibling checkout (`../cfsolve`) for the crate source,
and **bundle the patched dependencies** (wreq, btls-sys, http2) directly in this
repo's `vendor/` directory so the Chrome-154 TLS fingerprint patches are
self-contained.

`Cargo.toml` (root manifest — `[patch]` only honored here):

```toml
[dependencies]
cfsolve = { path = "../cfsolve", default-features = false }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "signal", "time"] }

[patch.crates-io]
btls-sys = { path = "vendor/btls-sys" }
wreq     = { path = "vendor/wreq" }
http2    = { path = "vendor/http2" }
```

- `default-features = false` is **mandatory**. The default `internals` feature
  pulls in the capture-proxy + analysis toolchain (hyper, rustls, rcgen, …)
  which is not needed for solving and bloats the build.
- The `[patch.crates-io]` block **must** live in the root manifest. The vendored
  `wreq`/`btls-sys`/`http2` (copied from `cfsolve/vendor/` into this repo's
  `vendor/`) add Chrome-154 ClientHello fields that the published crates cannot
  send. Without the patch, Cloudflare rejects the TLS fingerprint.
- The `vendor/` directory is committed to the repo (32 MB, ~1600 files) so no
  separate cfsolve vendor checkout is required for the patches. The cfsolve
  crate *source* is still a path dependency at `../cfsolve`.

## Build requirements

| Requirement | Reason |
| --- | --- |
| Rust 1.98.0 (pinned via `rust-toolchain.toml`) | cfsolve edition 2024. |
| `cmake` | Builds BoringSSL (vendored in `vendor/btls-sys/deps/boringssl`). |
| C/C++ compiler (`gcc`/`g++`) | Compiles BoringSSL. |
| `libclang` (shared lib) | `bindgen` runtime — generates BoringSSL FFI bindings. |
| `git` | BoringSSL source patching step. |

No system OpenSSL/pkg-config is required (BoringSSL is built from vendored
source). First build is slow (~1–3 min for BoringSSL); subsequent builds are
cached.

### Sandbox note

In the dev sandbox, `cmake` and `libclang` are obtained via pip:

```bash
pip install cmake libclang
export LIBCLANG_PATH="$(python3 -c 'import clang,os;print(os.path.join(os.path.dirname(clang.__file__),"native"))')"
export BINDGEN_EXTRA_CLANG_ARGS="-I/usr/lib/gcc/x86_64-linux-gnu/14/include -I/usr/local/include -I/usr/include/x86_64-linux-gnu -I/usr/include"
```

(The `BINDGEN_EXTRA_CLANG_ARGS` adds gcc's builtin-header dir so libclang finds
`stddef.h`.) In CI (Ubuntu), `apt-get install -y cmake libclang-dev` suffices.

## Public API used

```rust
// Load once at startup (blocking file IO + JSON parse + validation).
let browser: Browser = Browser::read(profile_path)?;

// Per-request (async, &self — safe to share via Arc<Browser>).
let options = cfsolve::Options {
    proxy: proxy_url.map(String::from),   // http/https/socks5/socks5h
    sink: None,
};

// Umbrella: navigates to `url`, then clears a challenge page OR solves a
// Turnstile widget. Returns Outcome::Token(String) or Outcome::Cleared(Clearance).
match browser.solve(&url, &options).await? {
    Outcome::Cleared(clearance) => { /* challenge page cleared */ }
    Outcome::Token(token)       => { /* Turnstile token */ }
}

// Clear only (fails with NotChallenged if the page is not a challenge).
let clearance: Clearance = browser.clear(&url, &options).await?;

// Clear a page the caller already fetched (builds a FetchedPage).
let clearance = browser.clear_fetched(fetched_page, &options).await?;
```

### Result types

```rust
pub struct Clearance {
    pub clearance: String,               // cf_clearance cookie value
    pub cookies: Vec<Cookie<'static>>,  // all cookies the browser would send
    pub page: PageDocument,              // protected page
}
pub struct PageDocument {
    pub url: Url,
    pub status: StatusCode,
    pub html: String,
    // referrer_policy is pub(crate) — not exposed
}
pub enum Outcome { Token(String), Cleared(Clearance) }
```

### `Browser::clear` vs `clear_fetched` vs `solve` — NOT interchangeable

- **`clear(&Url, &Options)`**: navigates to the URL itself, then clears the
  challenge. Fails with `NotChallenged` if the page is not a challenge.
- **`clear_fetched(FetchedPage, &Options)`**: the caller supplies an
  already-fetched challenge page (must use the profile's IP + UA). Use only when
  you pre-fetched the page yourself.
- **`solve(&Url, &Options)`**: umbrella — navigates, then **either** clears a
  challenge page **or** solves the first Turnstile widget. Returns `Outcome`.

We primarily use **`solve`** (it auto-detects challenge-vs-widget). We use
`clear` only if we specifically want challenge-page clearing and treat a
non-challenge page as an error. We do **not** use `clear_fetched` in the HTTP
path (we let cfsolve do the fetching).

## Fingerprint profile

- JSON file. Shipped example: `profiles/safari-26-ios.json`.
- The profile's `answers`/`challenge_page_answers` fields are **relative paths**
  resolved against the profile's parent directory. The profile + its sibling
  answer directory must travel together.
- Passed to `Browser::read(path)`. The path is **configurable** via
  `CFSOLVE_PROFILE` env var / `--profile` flag.
- **IP + UA binding**: `cf_clearance` is bound to the IP and User-Agent that
  produced it. If the server's egress IP differs from where the profile was
  captured, the clearance cookie will not validate. Use `--proxy` to route
  through the expected IP.

## Sessions — the key limitation

**cfsolve does NOT provide a persistent browser context between solves.** Each
`solve`/`clear` call constructs a fresh internal client with its own cookie jar,
connection pool, and proxy. There is no public API to:

1. Seed a new solve's cookie jar with previously obtained cookies, or
2. Keep a browser/tab alive between HTTP requests.

Therefore FlareSolverr "sessions" **cannot** maintain a real persistent browser
session. We implement the closest accurate behavior:

- A **session** is an entry in a `SessionRegistry` keyed by session ID.
- It stores the cookies extracted from the most recent `Clearance` (including
  `cf_clearance`), the session's proxy, and a TTL.
- On a `request.get`/`request.post` with an existing session, we re-run cfsolve
  (fresh solve) and store the new cookies. The stored cookies are returned to
  the client for retrieval but are **not** injected into the next cfsolve solve.
- `sessions.create` reserves an ID (and optional proxy/TTL) without spawning a
  browser.
- `sessions.list` / `sessions.destroy` manage the registry.

This is documented honestly in the README and API responses. We do not claim
that creating a session spawns a persistent browser.

## Error mapping

`cfsolve::Error` variants → API messages:

| Variant | API message | Retry? |
| --- | --- | --- |
| `Config(_)` | (startup failure — does not reach request handlers) | — |
| `Network(_)` | `"Unable to connect to target"` | yes |
| `Blocked{status}` | `"Target returned an error (status N) without a challenge"` | no |
| `Challenged{status}` | (internal: retry via `clear` after a `solve_turnstile` hit a challenge page) | yes |
| `NotChallenged` | page had no challenge — return the fetched page as a normal solution | — |
| `Rejected{stage,..}` | `"Cloudflare rejected the challenge response"` | yes |
| `Unsupported(_)` | `"The challenge type is not supported by the backend"` | no |

## Timeout

cfsolve has a **hardcoded 30s per-HTTP-request** timeout inside its client
builder (not configurable via `Options`). A single solve issues many sequential
HTTP requests, so wall-clock can be tens of seconds. We apply an **outer**
`tokio::time::timeout(maxTimeout)` around the solve call as a safety net. We do
not impose a timeout shorter than ~60s.
