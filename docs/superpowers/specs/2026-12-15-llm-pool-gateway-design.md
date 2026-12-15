# LLM Pool Gateway — Design Document

**Date:** 2026-12-15
**Status:** Draft (Pending User Approval)
**Project:** `duckapi` (Rust Multi-Provider OpenAI-Compatible API Gateway & Lightweight Web Panel)
**Target Platform:** RustOps (`v2.3+`)

---

## 1. Intent & Why

The user wants a lightweight, self-hosted Rust service deployable on RustOps with an embedded web panel that combines multiple API keys across multiple AI providers (especially free-tier providers like Groq, Google Gemini, OpenRouter, Cloudflare Workers AI, Pollinations, or any custom OpenAI-compatible endpoint) behind a single **OpenAI-compatible API** (`/v1/chat/completions`, `/v1/models`).

External OpenAI-compatible clients (OpenWebUI, Telegram bots, coding assistants, OpenAI Python/JS SDKs) point to one Base URL and one client API key, while the gateway transparently rotates keys, combines multiple providers inside virtual model pools (such as `auto`), and fails over automatically when a key hits `429` rate limits or upstream outages.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **OpenAI-compatible gateway:**
  - `POST /v1/chat/completions` supporting both non-streaming JSON and SSE streaming (`stream: true`), forwarding standard OpenAI parameters (`messages`, `temperature`, `top_p`, `max_tokens`, `tools`, `tool_choice`, `response_format`, `stop`, etc.) while substituting the target upstream `model`.
  - `GET /v1/models` returning active virtual pools and direct routable models in OpenAI's `{ object: "list", data: [...] }` schema.
  - `GET /health` returning `200 OK` JSON (`{ "status": "ok" }`) for RustOps healthchecks.
- **Cross-provider & multi-key combining:**
  - Store multiple API keys per provider and across different providers in persistent SQLite.
  - Combine keys from one or many providers into named **Pools** (virtual models like `auto`, `fast`, `smart`) with `priority` (ordered failover) or `round_robin` routing.
  - Support direct routing (`key:<name>` or `<provider>/<model>`) in addition to pool routing.
  - Automatic cooldown & transparent failover on retryable errors (`429`, `408`, `5xx`, network/timeout, `401`/`403`, `404`), before response headers are flushed.
- **Lightweight embedded Persian/RTL web panel:**
  - Served directly from the Rust binary at `/` (zero Node.js runtime or build stage).
  - Protected by admin login (`ADMIN_PASSWORD` env var + signed HttpOnly session cookie).
  - Manage Provider Keys (with one-click provider presets, live Test button, cooldown reset, enable/disable), Model Pools, Client API Keys, and an Overview/Playground tab with recent request logs.
- **RustOps `v2.3+` production readiness:**
  - Validated `rustops.toml` using `[services.sqlite]` (`/data/gateway.db`) so all keys and pools survive immutable release deploys and rollbacks.
  - Multi-stage BuildKit-cached `Dockerfile` (`CARGO_BUILD_JOBS=2`), non-root `appuser`, `.dockerignore`, `.gitignore`, `.env.example`.

### Non-Goals
- Multi-tenant SaaS accounts, billing, or token-cost accounting.
- Scraping or bypassing anti-bot gates on consumer web chat UIs.
- Embeddings, image generation, or audio endpoints in v1.
- Separate SPA frontend build pipeline (React/Vite).

### Anti-Goals
- **No secret leaks:** Never return raw upstream API keys in GET responses after saving, never log `Authorization` headers or key secrets, never commit `.env` or `.db` files.
- **No silent failover failures:** Never drop a request on a single key's `429` if another healthy key in the pool can serve it; never corrupt an already-started SSE stream by retrying mid-stream.
- **No ephemeral state loss:** Never store SQLite inside the release working directory.

---

## 3. Approaches Considered

1. **Approach 1 — Single-Binary Rust (`axum` + `reqwest` + bundled `rusqlite`) + Embedded Vanilla HTML/CSS/JS Panel *(Selected)***
   - *Pros:* Zero Node.js dependency, fast RustOps Docker builds with BuildKit cache, ~20–30 MB RAM footprint on small VPS hosts, single binary + persistent SQLite volume.
   - *Trade-offs:* Frontend is modular vanilla JS/CSS rather than React, which fits a lightweight admin panel well.
2. **Approach 2 — Rust Backend + Separate Vite/React Frontend *(Rejected)***
   - *Pros:* Richer SPA tooling for large multi-page dashboards.
   - *Trade-offs:* Heavier Docker build on constrained 2 vCPU RustOps VPS hosts, unnecessary complexity for a lightweight panel.
3. **Approach 3 — Stateless YAML Config *(Rejected)***
   - *Trade-offs:* Cannot add/edit/combine keys dynamically via the web panel or persist state across RustOps immutable releases.

---

## 4. Architecture & Data Model

### Runtime Stack (Builder Calls)
- **HTTP server:** `axum` (`0.8`) + `tokio` + `tower-http` (CORS, body limit, trace)
- **HTTP client:** `reqwest` (`0.12`, `rustls-tls`, `stream`, `json`, no OpenSSL system dependency)
- **Database:** `rusqlite` (`bundled` SQLite3) wrapped in a lightweight `Arc<Mutex<Connection>>` with `tokio::task::spawn_blocking` (or dedicated connection mutex for sub-millisecond local queries), `PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;`.
- **Auth & Crypto:** `sha2`, `hmac`, `hex`, `rand`, `subtle` (constant-time equality).
- **Embedded UI:** Static assets (`index.html`, `app.css`, `app.js`) embedded via `include_str!` and served with proper `Content-Type` and `Cache-Control: no-store` (or versioned) headers.

### Environment Variables
| Variable | Required | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `ADMIN_PASSWORD` | Yes | — | Password for web panel login (`/admin/api/login`) and HMAC signing secret derivation for admin session cookies. |
| `DATABASE_PATH` | Yes (auto-injected by RustOps `[services.sqlite]`) | `./data/gateway.db` (local dev fallback if unset) | SQLite database file path. |
| `PORT` | No | `8080` | Container HTTP listen port (`0.0.0.0:${PORT}`). |
| `GATEWAY_API_KEY` | No | — | Optional static Bearer key always accepted on `/v1/*` in addition to panel-managed Client Keys. |
| `RUST_LOG` | No | `info` | Logging level (`tracing_subscriber`). |

*Startup validation:* If `ADMIN_PASSWORD` is empty/unset, refuse to start with a clear error message. Ensure parent directory of `DATABASE_PATH` exists and set file permissions `0600` on Unix when created.

### SQLite Schema (Auto-Migrated on Startup)

1. **`upstream_keys`**
   - `id TEXT PRIMARY KEY` (UUID v4)
   - `name TEXT NOT NULL UNIQUE` (human label, e.g. `groq-main`, `gemini-1`)
   - `provider TEXT NOT NULL` (`groq` | `gemini` | `openrouter` | `cloudflare` | `pollinations` | `custom`)
   - `base_url TEXT NOT NULL` (OpenAI-compatible base URL without trailing `/chat/completions`, e.g. `https://api.groq.com/openai/v1`)
   - `api_key TEXT NOT NULL` (raw upstream key; empty string permitted only for keyless endpoints like Pollinations)
   - `default_model TEXT NOT NULL` (e.g. `llama-3.3-70b-versatile`)
   - `extra_headers_json TEXT NOT NULL DEFAULT '{}'` (JSON object of string->string headers, e.g. OpenRouter `HTTP-Referer`/`X-Title`)
   - `enabled INTEGER NOT NULL DEFAULT 1`
   - `cooldown_until INTEGER NOT NULL DEFAULT 0` (unix epoch seconds; `0` = healthy)
   - `last_error TEXT` (truncated to 240 chars, sanitized)
   - `last_status INTEGER`
   - `success_count INTEGER NOT NULL DEFAULT 0`
   - `error_count INTEGER NOT NULL DEFAULT 0`
   - `created_at INTEGER NOT NULL`
   - `updated_at INTEGER NOT NULL`

2. **`pools`**
   - `id TEXT PRIMARY KEY`
   - `name TEXT NOT NULL UNIQUE` (model alias clients pass in `model`, e.g. `auto`, `fast`)
   - `strategy TEXT NOT NULL DEFAULT 'priority'` (`priority` | `round_robin`)
   - `enabled INTEGER NOT NULL DEFAULT 1`
   - `created_at INTEGER NOT NULL`
   - *Seed on first boot:* Insert default pool `name = "auto"`, `strategy = "priority"`, `enabled = 1` if `pools` is empty.

3. **`pool_members`**
   - `id TEXT PRIMARY KEY`
   - `pool_id TEXT NOT NULL REFERENCES pools(id) ON DELETE CASCADE`
   - `upstream_key_id TEXT NOT NULL REFERENCES upstream_keys(id) ON DELETE CASCADE`
   - `model_override TEXT` (nullable/empty -> falls back to `upstream_keys.default_model`)
   - `priority INTEGER NOT NULL DEFAULT 100` (lower = tried earlier)
   - `enabled INTEGER NOT NULL DEFAULT 1`

4. **`client_keys`**
   - `id TEXT PRIMARY KEY`
   - `name TEXT NOT NULL`
   - `key_prefix TEXT NOT NULL` (first 10 chars, e.g. `dk_live_ab`)
   - `key_hash TEXT NOT NULL UNIQUE` (SHA-256 hex of full token)
   - `enabled INTEGER NOT NULL DEFAULT 1`
   - `request_count INTEGER NOT NULL DEFAULT 0`
   - `last_used_at INTEGER`
   - `created_at INTEGER NOT NULL`

5. **`request_logs`**
   - `id INTEGER PRIMARY KEY AUTOINCREMENT`
   - `created_at INTEGER NOT NULL`
   - `requested_model TEXT NOT NULL`
   - `pool_name TEXT`
   - `upstream_key_name TEXT`
   - `provider TEXT`
   - `upstream_model TEXT`
   - `status INTEGER NOT NULL`
   - `latency_ms INTEGER NOT NULL`
   - `stream INTEGER NOT NULL DEFAULT 0`
   - `error_summary TEXT`
   - *Retention:* On insert (or every N inserts), prune rows beyond the latest 200 entries so disk usage stays flat.

### Built-in Provider Presets (UI + Validation Reference)
| Provider ID | Display Name | Default Base URL | Example Default Model | Key Optional? |
| :--- | :--- | :--- | :--- | :--- |
| `groq` | Groq | `https://api.groq.com/openai/v1` | `llama-3.3-70b-versatile` | No |
| `gemini` | Google Gemini (AI Studio) | `https://generativelanguage.googleapis.com/v1beta/openai` | `gemini-2.5-flash` | No |
| `openrouter` | OpenRouter | `https://openrouter.ai/api/v1` | `openrouter/free` | No |
| `cloudflare` | Cloudflare Workers AI | `https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/v1` | `@cf/meta/llama-3.3-70b-instruct-fp8` | No |
| `pollinations` | Pollinations.ai | `https://text.pollinations.ai/openai` | `openai` | Yes |
| `custom` | Custom OpenAI-Compatible | *(user entered)* | *(user entered)* | Yes |

*(For Cloudflare Workers AI, the UI includes an Account ID helper field that fills `{ACCOUNT_ID}` into `base_url` automatically.)*

---

## 5. Routing, Rotation & Failover Behavior

### Client Authentication (`/v1/*`)
- Expects `Authorization: Bearer <token>`.
- Valid if constant-time equal to `GATEWAY_API_KEY` (when configured) OR `sha256(token)` matches an `enabled = 1` row in `client_keys` (updates `request_count` & `last_used_at`).
- On failure: returns `401` in OpenAI error JSON format:
  `{ "error": { "message": "Invalid API key", "type": "authentication_error", "code": "invalid_api_key" } }`.

### Candidate Resolution for `POST /v1/chat/completions`
Given `requested_model`:
1. **Named Pool match:** Look up an enabled row in `pools` where `name == requested_model`.
   - Load enabled `pool_members` joined with enabled `upstream_keys`.
   - **Zero-config convenience:** If `pool.name == "auto"` and it has zero explicit `pool_members`, dynamically include **all enabled `upstream_keys`** (priority `100`, using each key's `default_model`) so users can add keys and immediately call `model: "auto"`.
2. **Direct Key match:** If `requested_model` starts with `key:` (e.g. `key:groq-main` or `key:groq-main/llama-3.1-8b-instant`), split once on `/` after `key:` to target that specific enabled `upstream_key` (with optional model override; defaults to the key's `default_model`).
3. **Default-Model exact match:** Find all enabled `upstream_keys` whose `default_model == requested_model` (preserving slugs containing `/` such as `openrouter/free` or `@cf/meta/llama-3.3-70b-instruct-fp8`) and rotate across them.
4. **Provider-prefixed match (`<provider>:<model>`):** Split once on the first `:` — if the left side is a built-in non-custom provider (`groq`, `gemini`, `openrouter`, `cloudflare`, `pollinations`) and the right side is non-empty, target all enabled `upstream_keys` of that provider using the right side verbatim as the upstream model (e.g. `openrouter:meta-llama/llama-3.3-70b-instruct:free`, `groq:llama-3.1-8b-instant`). `custom` is intentionally excluded from prefix-pooling so unrelated custom endpoints are never mixed.
5. If no candidates exist -> return `404` OpenAI error JSON (`model_not_found`).

### `GET /v1/models` Catalog
Returns an instant, deterministic OpenAI `{ "object": "list", "data": [...] }` response without calling upstream `/models` endpoints:
1. All enabled pool names (e.g. `auto`, `fast`) with `owned_by: "pool"`.
2. All enabled upstream keys as `key:<name>` with `owned_by: "<provider>"`.
3. Deduplicated `<provider>:<default_model>` entries across enabled non-custom keys with `owned_by: "<provider>"`.
Every advertised ID routes directly back into `POST /v1/chat/completions`.

### Ordering & Cooldown Filtering
Cooldowns use two clean scopes so a single model's `429` or `404` never causes unnecessary collateral damage:
- **Key-wide cooldown (`upstream_keys.cooldown_until` in SQLite):** Set on `401`/`403` auth errors (`300s`) and `408`/`5xx`/network/timeout errors (`30s`). Disables that key across all models/pools until expiry.
- **Model-scoped cooldown (in-memory `HashMap<(key_id, model), unix_expiry>`):** Set on `429` rate limits (respecting numeric `Retry-After` clamped `5..=600s`, default `60s`). Allows the same key to fall back to a different `model_override` in a pool (e.g. `gemini-2.5-flash` -> `gemini-2.5-flash-lite`) while cooling down the rate-limited model!
- **`404` (model not found) never triggers key-wide cooldown:** For direct/provider requests, `404` is returned immediately without poisoning the key. Inside a **pool**, `404` records `last_error`/`last_status`, skips that member for the current request, and fails over to the next pool member.

When selecting candidates:
- A candidate `(key_id, resolved_model)` is cooling if `max(key.cooldown_until, model_cooldown[(key_id, resolved_model)]) > now`.
- Filter out cooling candidates. If **zero** healthy candidates remain: compute `min_wait = min(effective_expiry - now)`, log the `429`, and return `429` OpenAI error JSON with `Retry-After: <min_wait>` header.
- Order healthy candidates:
  - **`round_robin`:** Rotate the candidate slice by `cursor.fetch_add(1, Ordering::Relaxed) % len` (in-memory per-pool atomic counter).
  - **`priority`:** Group by `priority ASC`; within the same priority tier, rotate by the pool's atomic cursor so multiple keys at the same priority load-balance evenly.

### Upstream Proxy & Failover Execution
- Maximum attempts per request: `min(healthy_candidates.len(), 6)`.
- For each candidate:
  - Validate `base_url` is `http://` or `https://` (SSRF hygiene: disallow file/non-http schemes).
  - Clone incoming JSON object, overwrite `"model"` with candidate's resolved upstream model.
  - Send `POST {base_url.trim_end_matches('/')}/chat/completions` with `Content-Type: application/json`, optional `Authorization: Bearer <api_key>`, and any `extra_headers_json` entries.
  - Timeouts: 10s connect timeout, 60s wait for response headers; streaming body itself has no artificial short total timeout (idle chunk timeout handled cleanly by reqwest/tokio).
  - **2xx response:**
    - Increment `success_count`, clear `last_error`, record `last_status`, insert `request_logs` row.
    - Add diagnostic headers: `X-Gateway-Provider`, `X-Gateway-Key`, `X-Gateway-Model`.
    - If `stream == true` (or response `Content-Type` contains `text/event-stream`): stream bytes directly with `Content-Type: text/event-stream`, `Cache-Control: no-cache`, `X-Accel-Buffering: no`.
    - Else: return upstream status + JSON body directly.
  - **Retryable failure** (network/timeout error OR HTTP `401`, `403`, `408`, `429`, `500`, `502`, `503`, `504`, plus `404` only when routing through a Pool):
    - Apply the appropriate key-wide or model-scoped cooldown described above, increment `error_count`, save sanitized truncated `last_error` & `last_status`.
    - If a key-wide cooldown was triggered, skip any remaining candidates in this request sharing the same `upstream_key_id`.
    - Continue to next candidate.
  - **Non-retryable client error** (`400`, `413`, `422`, or `404` on a direct non-pool request):
    - Do **not** cooldown key; log request and pass through upstream error response to client.
- If all attempts fail: insert `request_logs` entry and return `502` (or `429` if all failures were `429`) in OpenAI error JSON format with last sanitized error detail.

---

## 6. Security & Admin API Surface

### Admin Authentication
- `POST /admin/api/login`: accepts `{ "password": "..." }`, compares constant-time against `ADMIN_PASSWORD`. On match, sets `HttpOnly; SameSite=Lax; Path=/; Max-Age=604800` cookie (`duckapi_session`) formatted as `<expiry_unix>.<hmac_sha256_hex>` signed with a key derived from `ADMIN_PASSWORD` + server boot-or-persistent salt (use `HMAC(ADMIN_PASSWORD, "duckapi-session-v1")` so sessions survive container restarts while invalidating immediately if `ADMIN_PASSWORD` changes). Include `Secure` flag automatically when request arrives over HTTPS (`X-Forwarded-Proto: https`).
- `POST /admin/api/logout`: clears session cookie.
- `GET /admin/api/session`: returns `{ "authenticated": bool }`.
- All other `/admin/api/*` routes require a valid session cookie (return `401` JSON otherwise).
- Basic login brute-force protection: in-memory per-IP sliding failure throttle (max 10 failed logins per 60s -> `429`). Client IP is extracted from `X-Real-IP` (overwritten by RustOps's Nginx reverse proxy), falling back to the rightmost `X-Forwarded-For` hop, falling back to TCP peer `SocketAddr` (for direct local dev).

### Admin Endpoints
- `GET /admin/api/overview` — summary stats (total/active/cooling keys, pools, client keys, all-time total success/error counts from `upstream_keys`, plus recent avg latency computed from retained logs) + recent 50 `request_logs` + built-in provider presets metadata.
- `GET /admin/api/keys` — list `upstream_keys` with `api_key_masked` (never raw `api_key`) and effective `cooldown_remaining_secs` (taking the max of SQLite key-wide cooldown and any active in-memory model-scoped `429` cooldowns, plus per-model cooldown list if active).
- `POST /admin/api/keys` — create upstream key.
- `PUT /admin/api/keys/{id}` — update upstream key (if `api_key` is omitted or empty on edit, preserve existing stored key unless `clear_api_key: true`).
- `DELETE /admin/api/keys/{id}` — delete key (cascades pool memberships).
- `POST /admin/api/keys/{id}/test` — send a tiny 1-token / short `Hi` test call to the key's upstream `/chat/completions`, return `{ ok, status, latency_ms, reply_preview, error }` and update key health accordingly.
- `POST /admin/api/keys/{id}/reset-cooldown` — set `cooldown_until = 0`, clear `last_error`, and clear all in-memory model-scoped cooldowns for that key.
- `GET /admin/api/pools` — list pools with their ordered members.
- `POST /admin/api/pools` — create pool (`name`, `strategy`, `enabled`, `members[]`).
- `PUT /admin/api/pools/{id}` — update pool metadata and replace its `members[]` atomically in a SQLite transaction.
- `DELETE /admin/api/pools/{id}` — delete pool.
- `GET /admin/api/client-keys` — list client keys (prefix + metadata only; never hash or raw key).
- `POST /admin/api/client-keys` — generate `dk_<32 random hex>`, store SHA-256 hash, return raw token **once**.
- `PATCH /admin/api/client-keys/{id}` — toggle `enabled`.
- `DELETE /admin/api/client-keys/{id}` — revoke/delete key.
- `POST /admin/api/playground` — authenticated admin proxy into the exact same gateway router (so the user can test any pool or key right from the panel without copying a client key!).

---

## 7. Lightweight Web Panel UX (Persian / RTL)

- Clean, crisp, low-noise RTL Persian UI (`dir="rtl"`, `lang="fa"`), dark-mode default with optional clean surface contrast, `Vazirmatn` (graceful system fallback), `tabular-nums` for latencies/counts/cooldowns, LTR monospace (`dir="ltr"`) for URLs, model IDs, masked keys, and curl snippets.
- **4 clear sections** in a compact top/side nav:
  1. **داشبورد و تست زنده (Dashboard & Playground):** KPI cards, interactive chat test box (select pool/model, toggle streaming, send prompt, inspect response + badge showing which provider/key/model served it + latency), recent request log table.
  2. **کلیدهای سرویس‌دهنده (Provider Keys):** Quick preset selector (Groq / Gemini / OpenRouter / Cloudflare / Pollinations / Custom), add/edit modal, status pills (`سالم`, `Cooldown: 42s`, `غیرفعال`), 1-click **Test**, **Reset Cooldown**, **Toggle**, **Delete**.
  3. **استخرهای مدل (Model Pools):** View & edit `auto` and custom pools, pick `اولویت + Failover` or `چرخشی (Round-Robin)`, add/remove/reorder members from ANY provider with optional per-member model override.
  4. **کلیدهای API و راهنمای اتصال (Client Keys & Connect):** Create/revoke gateway keys (one-time copy modal), ready-to-copy Base URL + `curl` + OpenAI Python/JS SDK + OpenWebUI setup snippets.
- All 4 UI states implemented cleanly on every view: loading skeleton/spinner, actionable empty states (e.g., "هنوز کلیدی ثبت نشده — اولین کلید رایگان Groq یا Gemini را اضافه کنید"), inline error banners, and toast confirmations.

---

## 8. RustOps `v2.3+` Deployment Configuration

- **`rustops.toml`**:
  ```toml
  schema_version = 1

  [project]
  name = "duckapi"
  runtime = "docker"

  [network]
  port = 8080
  subdomain = "duckapi"
  alias = "duckapi"
  max_body_size = "10m"

  [services.sqlite]
  enabled = true
  path = "/data/gateway.db"
  env = "DATABASE_PATH"
  format = "raw"

  [env]
  required = ["ADMIN_PASSWORD", "DATABASE_PATH"]

  [healthcheck]
  type = "http"
  path = "/health"
  timeout_secs = 5

  [deployment]
  rollback_on_failure = true
  ```
- **`Dockerfile`**: Multi-stage Rust BuildKit Dockerfile with `--mount=type=cache` for Cargo registry/git and `target`, `ENV CARGO_BUILD_JOBS=2`, copying `Cargo.toml`/`Cargo.lock` before `src` for fast layer caching, slim Debian runtime (`ca-certificates`), non-root `appuser` owning `/data`, `EXPOSE 8080`.
- **Security gates verified:** zero `.env`/keys committed, loopback-safe `0.0.0.0:8080` inside container, named SQLite volume via RustOps `[services.sqlite]`, `.dockerignore` + `.gitignore` + `.env.example`.

---

## 9. Left to the Builder
- Exact Cargo crate minor versions compatible with `rustc 1.100.1` and Docker `rust:1-slim`.
- Internal Rust module layout (`src/config.rs`, `src/db.rs`, `src/auth.rs`, `src/router.rs`, `src/admin.rs`, `src/openai.rs`, `src/main.rs`, `web/*`).
- Exact CSS palette tokens and micro-interactions (following `emil-design-eng` & `modern-web-guidance` principles).
- Unit/integration tests covering routing priority/round-robin, cooldown & failover across mock HTTP upstreams, streaming SSE passthrough, auth & masking guarantees.
