# API Specification

The API implemented by `flaresolverr-rs` is **FlareSolverr-compatible**. It
follows the original Python FlareSolverr and the `flaresolverr-go` reference.

## Endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET`  | `/`        | Service information (`{msg, version, userAgent}`). |
| `GET`  | `/health`  | Health check (`{status, message, version, userAgent, ...}`). |
| `POST` | `/v1`      | Main command endpoint (JSON body). |

`POST /` is also accepted as a legacy alias of `POST /v1`.

All responses are `application/json; charset=utf-8`. A trailing newline may be
present.

## `GET /`

```json
{
  "msg": "FlareSolverr is ready!",
  "version": "v0.1.0",
  "userAgent": "Mozilla/5.0 ..."
}
```

`userAgent` is the profile's `transport.headers.User-Agent` (the UA cfsolve
advertises). Falls back to a placeholder if the profile does not specify one.

## `GET /health`

```json
{
  "status": "ok",
  "message": "FlareSolverr is ready",
  "version": "v0.1.0",
  "userAgent": "Mozilla/5.0 ...",
  "startTimestamp": 1700000000000,
  "endTimestamp":   1700000000123
}
```

## `POST /v1` — Request body

| Field | Type | Notes |
| --- | --- | --- |
| `cmd` | string | **Required**. One of: `request.get`, `request.post`, `sessions.create`, `sessions.list`, `sessions.destroy`. |
| `url` | string | Required for `request.get`/`request.post`. Scheme `http`/`https`. |
| `maxTimeout` | int (ms) | Default `60000`. Max `600000`. Clamped. Used as outer timeout. |
| `session` | string | Optional for requests; auto-generated for `sessions.create` if omitted (UUID). |
| `session_ttl_minutes` | int | Minutes, 1–1440. Default 30. Per-session TTL override. |
| `cookies` | array | Request cookies (`{name,value,domain,path,secure,httpOnly}`), max 100. *(Stored in the session but NOT injected into cfsolve solves — cfsolve has no public cookie-seeding API.)* |
| `postData` | string | Required for `request.post`. Form-urlencoded by default. |
| `contentType` | string | `application/x-www-form-urlencoded` (default) or `application/json`. |
| `headers` | object | `map[string]string`, max 50. *(Accepted but passed through as informational; cfsolve uses the profile's TLS/HTTP fingerprint.)* |

Unsupported fields (`returnScreenshot`, `executeJs`, `download`, `waitInSeconds`,
`browserFlags`, etc.) are **ignored** with a logged warning, except when a field
requests an unsupported operation — then an explicit `"unsupported operation"`
error is returned.

### Commands

| Command | Behavior |
| --- | --- |
| `request.get` | Solve/clear the Cloudflare challenge on `url`, return HTML+cookies. |
| `request.post` | Same but POST `postData`. *(cfsolve's `clear`/`solve` navigate via GET; POST body semantics are limited — see BACKEND.md.)* |
| `sessions.create` | Create a session. If `session` omitted, a UUID is generated. Idempotent: creating an existing ID returns `"Session already exists."`. |
| `sessions.list` | Return `sessions: ["id", ...]`. |
| `sessions.destroy` | Destroy a session by ID. Unknown → error. |

## `POST /v1` — Response

### Success

```json
{
  "status": "ok",
  "message": "Challenge solved successfully",
  "startTimestamp": 1700000000000,
  "endTimestamp":   1700000005000,
  "version": "v0.1.0",
  "solution": {
    "url": "https://example.com/",
    "status": 200,
    "response": "<html>...</html>",
    "cookies": [
      {
        "name": "cf_clearance",
        "value": "...",
        "domain": ".example.com",
        "path": "/",
        "expires": 1704153600.0,
        "size": 64,
        "httpOnly": true,
        "secure": true,
        "sameSite": "None"
      }
    ],
    "userAgent": "Mozilla/5.0 ..."
  }
}
```

### Error (HTTP 200)

```json
{
  "status": "error",
  "message": "<descriptive message>",
  "startTimestamp": 1700000000000,
  "endTimestamp":   1700000000123,
  "version": "v0.1.0"
}
```

### Session commands

- `sessions.create` success → `sessions: ["<id>"]`.
- `sessions.list` success → `sessions: ["id1","id2"]`.

## Cookie object (response)

| Field | Type | Notes |
| --- | --- | --- |
| `name` | string | |
| `value` | string | |
| `domain` | string | |
| `path` | string | |
| `expires` | float | Unix seconds (fractional). `0` if session cookie. |
| `size` | int | `name=value` length. |
| `httpOnly` | bool | |
| `secure` | bool | |
| `session` | bool | true if no expiry. |
| `sameSite` | string | `"Strict"`/`"Lax"`/`"None"`. |

## Timestamps

`startTimestamp` / `endTimestamp` are **integer Unix milliseconds** (`i64`).

## HTTP status codes

| Situation | HTTP | JSON status |
| --- | --- | --- |
| Success | 200 | `"ok"` |
| Application error (validation, unknown command, backend failure) | 200 | `"error"` |
| Wrong Content-Type (strict) | 415 | `"error"` |
| Wrong method on `/v1` | 405 | `"error"` |

## Validation rules (selected)

- `cmd` required, ≤64 chars; unknown → `Unknown command: "<cmd>"`.
- `url` required for requests; scheme `http`/`https`; ≤8192 chars.
- `maxTimeout` ≥0, ≤600000.
- `postData` required for `request.post`, ≤256KiB.
- `cookies` ≤100; `name` non-empty ≤256; `value` ≤4096; `path` no `..`.
- `headers` ≤50 entries.
- `session` (when supplied) 1–128 chars, alphanumeric + `-`/`_`.
- `session_ttl_minutes` 0–1440 (0 = server default).

## Versioning

`version` field reports the Cargo package version (e.g. `v0.1.0`). Tags and
GitHub releases follow `v0.x.x`.
