# LLM Pool Gateway (`duckapi`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (or subagent-driven-development) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a lightweight, single-binary Rust OpenAI-compatible multi-provider LLM API gateway with an embedded Persian RTL web panel, persistent SQLite state, automatic cooldown/failover, and full RustOps `v2.3+` deployment readiness.

**Architecture:** One Axum HTTP server (`src/lib.rs`, `src/main.rs`) backed by bundled SQLite (`rusqlite` in WAL mode) for upstream keys, pools, client keys, and bounded request logs. Incoming `/v1/chat/completions` requests resolve candidates through a deterministic 4-step router with key-wide and `(key_id, model)` cooldowns, streaming SSE or JSON back to OpenAI-compatible clients. The Persian RTL web panel (`web/index.html`, `web/app.css`, `web/app.js`) is embedded directly via `include_str!` and authenticated via signed HttpOnly cookies.

**Tech Stack:** Rust (`edition = "2021"`), `axum 0.8`, `tokio`, `tower-http`, `reqwest 0.12` (`rustls-tls`, `stream`), `rusqlite 0.32` (`bundled`), `sha2`/`hmac`/`subtle`, vanilla HTML/CSS/JS (RTL Persian), Docker BuildKit multi-stage, RustOps `v2.3+`.

**Spec:** [2026-12-15-llm-pool-gateway-design.md](file:///home/loopy/Downloads/duckapi/docs/superpowers/specs/2026-12-15-llm-pool-gateway-design.md)

## Global Constraints
- Single Rust binary, zero Node.js runtime or frontend build pipeline.
- Never return raw upstream `api_key` values in any GET response or write them to logs.
- SQLite stored at `DATABASE_PATH` (RustOps `[services.sqlite]` `/data/gateway.db`, `0600` file perms, WAL + `busy_timeout = 5000` + `foreign_keys = ON`).
- Container binds `0.0.0.0:${PORT:-8080}`; `/health` returns `200 OK` JSON `{ "status": "ok" }`.
- `rustops.toml` (`schema_version = 1`), BuildKit-cached `Dockerfile` (`CARGO_BUILD_JOBS=2`), non-root `appuser` owning `/data`, `.dockerignore`, `.gitignore`, `.env.example`, zero committed secrets.

## Review Focus
- `openrouter/free` and `@cf/meta/...` exact default-model routing must not strip the provider prefix before sending `"model"` upstream.
- Client `404` on a direct `<provider>:<bad-model>` call must never put healthy keys into cooldown.
- Same-key multi-model failover inside a pool must still succeed on model B when model A on that same key gets `429`.
- Login brute-force throttle must key on `X-Real-IP` (or rightmost `X-Forwarded-For` hop / peer IP), never leftmost spoofable `X-Forwarded-For`.
- Updating an upstream key with empty `api_key` must preserve the existing secret unless `clear_api_key: true` is passed.

---

### Task 1: Project Scaffold, Config, Presets & Git Initialization
**Files:**
- Create: `Cargo.toml`, `.gitignore`, `.dockerignore`, `.env.example`, `src/config.rs`, `src/lib.rs`, `src/main.rs`
**Interfaces:**
- Produces: `Config::from_env()`, `ProviderPreset`, `builtin_presets()`, `validate_http_url(&str)`, `mask_secret(&str)`, `is_builtin_non_custom_provider(&str)`.
- [ ] Write `Cargo.toml`, `.gitignore`, `.dockerignore`, `.env.example`, and `src/config.rs` with unit tests for URL validation, secret masking, and preset catalog.
- [ ] Run `git init -b main` (after `.gitignore`) and verify `cargo test config` passes.
- [ ] Commit `chore: initial project scaffold and config`.

### Task 2: SQLite Store & Auth Layer
**Files:**
- Create: `src/db.rs`, `src/auth.rs`
**Interfaces:**
- Consumes: `Config`, `mask_secret`, `validate_http_url`
- Produces: `Db::open(path)`, CRUD for `upstream_keys`, `pools` + `pool_members`, `client_keys`, `request_logs` (200-row prune), `OverviewStats`; `AuthManager` (constant-time admin password check, HMAC cookie sign/verify, `extract_client_ip`, login throttle, `verify_gateway_bearer`).
- [ ] Implement `src/db.rs` with migrations, `auto` pool seed, and unit tests (CRUD, secret preservation on edit, log pruning at 200, cascade deletes).
- [ ] Implement `src/auth.rs` with unit tests (HMAC cookie tamper/expiry rejection, constant-time compare, `X-Real-IP`/rightmost `XFF` extraction, 10-attempt login throttle, client key hashing).
- [ ] Run `cargo test` and commit `feat: add sqlite persistence and auth layer`.

### Task 3: Multi-Provider Router, Cooldowns & OpenAI Gateway API
**Files:**
- Create: `src/router.rs`, `src/openai.rs`
**Interfaces:**
- Consumes: `Db`, `AuthManager`, `Config`
- Produces: `GatewayRouter` (`resolve_candidates`, `chat_completions`, `list_models`, `test_upstream_key`, `effective_cooldown_info`, `clear_key_cooldowns`), `openai::routes()`.
- [ ] Implement `src/router.rs` (4-rule candidate precedence, key-wide + `(key_id, model)` cooldowns, atomic round-robin/priority ordering, SSE & JSON proxy with failover loop and `X-Accel-Buffering: no`, sanitized error truncation).
- [ ] Implement `src/openai.rs` (`POST /v1/chat/completions`, `GET /v1/models`, OpenAI error JSON envelope).
- [ ] Write integration tests in `tests/gateway_e2e.rs` with local mock upstream HTTP servers covering all Review Focus cases and SSE streaming failover.
- [ ] Run `cargo test` and commit `feat: add multi-provider router and OpenAI gateway`.

### Task 4: Admin API & Embedded Persian RTL Web Panel
**Files:**
- Create: `src/admin.rs`, `web/index.html`, `web/app.css`, `web/app.js`
- Modify: `src/lib.rs`, `src/main.rs`
**Interfaces:**
- Consumes: `Db`, `AuthManager`, `GatewayRouter`, `builtin_presets()`
- Produces: Complete Axum router with `/health`, `/v1/*`, `/admin/api/*`, and embedded UI at `/`, `/assets/app.css`, `/assets/app.js`.
- [ ] Implement `src/admin.rs` with all `/admin/api/*` endpoints + playground proxy + session cookie middleware.
- [ ] Implement `web/index.html`, `web/app.css`, `web/app.js` following `modern-web-guidance` and `emil-design-eng` (RTL Persian UI, native `<dialog>` modals, 4 tabs: Dashboard/Playground, Provider Keys with presets & live test, Model Pools builder, Client Keys & code snippets; all 4 UI states).
- [ ] Extend `tests/gateway_e2e.rs` to verify admin login, cookie protection, masked keys, pool CRUD, client key generation, and playground routing.
- [ ] Run `cargo test` and commit `feat: add admin API and embedded Persian web panel`.

### Task 5: RustOps Deployment Packaging, Docker Build & Live Verification
**Files:**
- Create: `rustops.toml`, `Dockerfile`, `README.md`
**Interfaces:**
- RustOps `v2.3+` compliant manifest + BuildKit Dockerfile.
- [ ] Write `rustops.toml`, multi-stage BuildKit `Dockerfile`, and concise `README.md`.
- [ ] Verify `cargo test`, `cargo clippy --all-targets`, RustOps security gates (`git ls-files` secret check), and `docker build .`.
- [ ] Start server locally and verify live UI end-to-end via the `browser` subagent (login, add keys, create pool, test playground, inspect empty/error/success states, RTL layout).
- [ ] Commit `chore: add RustOps manifest, BuildKit Dockerfile, and docs`.
