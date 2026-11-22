# flaresolverr-rs (Serverless)

A [FlareSolverr](https://github.com/FlareSolverr/FlareSolverr)-compatible API
deployed as a Vercel serverless function, backed by
[cfsolve](https://github.com/chris124567/cfsolve) for Cloudflare challenge
solving — **no real browser, no WebDriver, no Chrome/Chromium**.

> This branch (`serverless`) is dedicated to Vercel deployment. For the
> standalone binary build (Linux/Android), see the `main` branch.

## How it works

```
Client ──► Vercel Serverless Function (Rust + axum)
                    │
                    ├── cfsolve Browser (embedded profile, in-memory)
                    │         │
                    │         └── solves Cloudflare challenge
                    │              (TLS fingerprint + challenge VM)
                    │
                    └── Upstash Redis (sessions, cookies, TTL)
                              │
                              └── persists across invocations
```

The cfsolve fingerprint profile and answer files are embedded at compile
time via `include_str!` — no filesystem access at runtime. Sessions are
stored in Upstash Redis via its REST API, so they persist across
serverless function invocations.

## API

### Endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `POST` | `/v1` | FlareSolverr command endpoint (JSON) |

### Commands

- `request.get` — solve a Cloudflare challenge on a URL
- `request.post` — solve via POST (limited; cfsolve navigates via GET)
- `sessions.create` — create a session (auto-generates a UUID if `session` is omitted)
- `sessions.list` — list active session IDs
- `sessions.destroy` — destroy a session by ID

### Example

```bash
curl -s https://your-app.vercel.app/v1 \
  -H "Content-Type: application/json" \
  ${AUTH_HEADER} \
  -d '{
    "cmd": "request.get",
    "url": "https://nopecha.com/captcha/cloudflare",
    "maxTimeout": 120000
  }' | jq .
```

Response:

```json
{
  "status": "ok",
  "message": "Challenge solved successfully",
  "startTimestamp": 1700000000000,
  "endTimestamp": 1700000005000,
  "version": "v0.1.8",
  "solution": {
    "url": "https://nopecha.com/captcha",
    "status": 200,
    "response": "<html>...</html>",
    "cookies": [
      {
        "name": "cf_clearance",
        "value": "...",
        "domain": ".nopecha.com",
        "path": "/",
        "httpOnly": true,
        "secure": true,
        "sameSite": "None"
      }
    ],
    "userAgent": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 ...)"
  }
}
```

### Session management

Sessions store the `cf_clearance` cookie and other metadata in Upstash
Redis with a TTL (default: 30 minutes). When a `request.get` is made
with an existing session that has a valid `cf_clearance`, the server
tries a cookie-replay fast path first (plain HTTP fetch with the stored
cookie) before falling back to a full cfsolve challenge solve.

```bash
# Create a session
curl -s https://your-app.vercel.app/v1 \
  -H "Content-Type: application/json" \
  ${AUTH_HEADER} \
  -d '{"cmd": "sessions.create", "session": "my-session"}'

# List sessions
curl -s https://your-app.vercel.app/v1 \
  -H "Content-Type: application/json" \
  ${AUTH_HEADER} \
  -d '{"cmd": "sessions.list"}'

# Destroy a session
curl -s https://your-app.vercel.app/v1 \
  -H "Content-Type: application/json" \
  ${AUTH_HEADER} \
  -d '{"cmd": "sessions.destroy", "session": "my-session"}'
```

## Deployment

### Prerequisites

1. A [Vercel](https://vercel.com) account (Hobby plan is free)
2. An [Upstash Redis](https://upstash.com) database (free tier:
   500K commands/month, 256 MB storage)

### Step 1: Create Upstash Redis

1. Go to https://console.upstash.com
2. Create a new Redis database (choose a region close to your Vercel
   deployment, e.g. `us-east-1` / `iad1`)
3. Copy the **REST URL** and **REST Token** from the database details page

### Step 2: Deploy to Vercel

```bash
# Clone this branch
git clone -b serverless https://github.com/cestrenium/flaresolverr-rs.git
cd flaresolverr-rs

# Install Vercel CLI (if not already installed)
npm i -g vercel

# Deploy
vercel --prod
```

During the first deployment, Vercel will detect the Rust runtime
automatically. The build compiles BoringSSL from vendored source, which
takes a few minutes on the first build.

### Step 3: Set environment variables

In the Vercel dashboard (Settings → Environment Variables), add:

| Variable | Required | Description |
| --- | --- | --- |
| `UPSTASH_REDIS_REST_URL` | Yes | Upstash Redis REST URL (e.g. `https://xxx.upstash.io`) |
| `UPSTASH_REDIS_REST_TOKEN` | Yes | Upstash Redis REST token |
| `FLARESOLVERR_AUTH_TOKEN` | No | Bearer token for API auth. If set, all `/v1` requests require `Authorization: Bearer <token>`. If unset, auth is disabled. |
| `PROXY` | No | Outbound proxy URL (http/https/socks5/socks5h) for cfsolve. Use if your Vercel region's IP is blocked by Cloudflare. |

### Step 4: Verify

```bash
# Health check (no auth required)
curl https://your-app.vercel.app/health

# Solve a challenge
curl https://your-app.vercel.app/v1 \
  -H "Content-Type: application/json" \
  -d '{"cmd":"request.get","url":"https://nopecha.com/captcha/cloudflare","maxTimeout":120000}'
```

## Authentication

Bearer token authentication is **optional**. When the
`FLARESOLVERR_AUTH_TOKEN` environment variable is set, all requests to
`/v1` must include the `Authorization` header:

```bash
AUTH_HEADER="-H \"Authorization: Bearer your-secret-token\""
```

When the variable is not set, the API is open (no auth required), matching
the original FlareSolverr behavior.

## Architecture

### Embedded profile

The cfsolve fingerprint profile (`safari-26-ios.json`, ~15 KB) and its
answer files (`answers.json` ~181 KB, `challenge-page-answers.json`
~182 KB) are embedded into the binary at compile time via `include_str!`.
The `Browser` is constructed via `Browser::try_new()`, which takes
pre-parsed JSON — no filesystem IO at runtime. Total embedded size:
~378 KB.

### Session persistence (Upstash Redis)

Sessions are stored as JSON objects in Upstash Redis with a TTL:

| Operation | Redis command |
| --- | --- |
| Create | `SET session:{id} {json} EX {ttl}` |
| Get (cookie-replay) | `GET session:{id}` |
| Destroy | `DEL session:{id}` |
| List | `KEYS session:*` |

Upstash's REST API is used (not the TCP protocol) because each command
is a stateless HTTPS call — ideal for serverless where there's no
persistent TCP connection between invocations.

### Vercel limits (Hobby plan)

| Resource | Limit | Usage |
| --- | --- | --- |
| Timeout | 300s | cfsolve solves take 5-95s |
| Memory | 2 GB | Rust binary uses ~50 MB |
| Bundle | 250 MB | Binary + embedded profile: ~40 MB |
| Rust runtime | Beta (first-party) | axum supported via `vercel_runtime` |

## Known limitations

- **No JavaScript execution** beyond cfsolve's challenge-solving VM
- **No screenshots, browser tabs, local/session storage** — no real browser
- **No persistent browser session** — each solve is independent (cookie-replay mitigates this)
- **IP + UA binding**: `cf_clearance` is bound to the IP and User-Agent that produced it. If the Vercel function's egress IP is blocked by Cloudflare, use the `PROXY` env var
- **Cold start**: the first request after a function spin-down may take 10-20s to initialize the cfsolve Browser
- **`request.post`**: cfsolve's `solve`/`clear` navigate via GET; POST-body solving is best-effort

## Project structure

```
api/
  v1.rs                 Vercel serverless handler (embedded profile, Redis sessions)
src/
  auth.rs               Optional Bearer token authentication middleware
  session_redis.rs      Upstash Redis session store (REST API)
  backend.rs            cfsolve solver + cookie-replay fast path
  server.rs             axum router with auth middleware
  ...
cfsolve/                cfsolve backend (sibling dependency)
  profiles/
    safari-26-ios.json          Fingerprint profile (embedded at compile time)
    safari-26-ios/
      answers.json               Challenge answers (embedded)
      challenge-page-answers.json  Challenge-page answers (embedded)
vercel.json             Vercel deployment configuration
```

## License

MIT
