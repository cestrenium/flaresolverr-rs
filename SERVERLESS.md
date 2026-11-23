# flaresolverr-rs Serverless (Vercel)

This branch (`serverless`) adapts flaresolverr-rs for deployment on Vercel
serverless functions.

## Architecture

### Profile embedding

The cfsolve fingerprint profile and answer files are embedded at compile
time via `include_str!` in `api/v1.rs`:

```rust
const PROFILE_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios.json");
const ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/answers.json");
const CHALLENGE_PAGE_ANSWERS_JSON: &str = include_str!("../cfsolve/profiles/safari-26-ios/challenge-page-answers.json");
```

The `Browser` is built via `Browser::try_new()` (not `Browser::read()`), which
takes pre-parsed JSON values and requires no filesystem access at runtime.
Total embedded size: ~378 KB.

### Session management: Upstash Redis

Sessions are stored in Upstash Redis via the REST API (stateless HTTPS
calls, no TCP connection pooling needed). Each session is a JSON object
stored with a TTL:

- `SET session:{id} {json} EX {ttl}` — create
- `GET session:{id}` — retrieve (for cookie-replay fast path)
- `DEL session:{id}` — destroy
- `KEYS session:*` — list

#### Setup

1. Create a free Upstash Redis database at https://upstash.com
2. Set environment variables in Vercel:
   - `UPSTASH_REDIS_REST_URL` — e.g. `https://xxx.upstash.io`
   - `UPSTASH_REDIS_REST_TOKEN` — your REST token

Free tier: 500K commands/month, 256 MB storage — ample for hundreds of
sessions.

### Bearer token authentication

Optional. When `FLARESOLVERR_AUTH_TOKEN` env var is set, all requests to
`/v1` must include `Authorization: Bearer <token>`. If not set, auth is
disabled (open access, same as FlareSolverr default).

### Vercel limits (Hobby plan)

- **Timeout**: 300 seconds (sufficient — cfsolve solves take 5-60s)
- **Memory**: 2 GB
- **Bundle**: 250 MB (Rust binary with embedded profile: ~40 MB)
- **Rust runtime**: First-party (beta), supports axum via `vercel_runtime`

## Deployment

```bash
# Install Vercel CLI
npm i -g vercel

# Deploy
vercel --prod
```

Set these environment variables in Vercel:
- `UPSTASH_REDIS_REST_URL`
- `UPSTASH_REDIS_REST_TOKEN`
- `FLARESOLVERR_AUTH_TOKEN` (optional — if set, enables Bearer auth)
- `PROXY` (optional — outbound proxy for cfsolve)
