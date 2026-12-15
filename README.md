# DuckAPI — Multi-Provider OpenAI-Compatible LLM Pool Gateway

A lightweight, single-binary Rust gateway + embedded Persian RTL web panel for combining multiple API keys from multiple AI providers (**Groq**, **Google Gemini**, **OpenRouter**, **Cloudflare Workers AI**, **Pollinations.ai**, or any custom OpenAI-compatible endpoint) behind one unified OpenAI API (`/v1/chat/completions`, `/v1/models`).

Built to deploy cleanly on **RustOps `v2.3+`** with persistent SQLite (`/data/gateway.db`) and BuildKit-cached Docker builds.

## Features
- **OpenAI-Compatible Gateway:** `POST /v1/chat/completions` (full SSE streaming + non-streaming) and `GET /v1/models`.
- **Multi-Provider & Multi-Key Combining:** Combine keys from the same or different providers into virtual pools (`auto`, `fast`, etc.) using `priority` failover or `round_robin`.
- **Smart Two-Tier Cooldowns:**
  - `429` rate limits apply per `(key, model)` cooldown (allowing same-key fallback to another model in a pool).
  - `401`/`403` and `5xx`/network errors apply key-wide cooldown and skip that key for the rest of the attempt chain.
  - `404` never poisons healthy keys.
- **Lightweight Embedded Persian RTL Web Panel (`/`):** Zero Node.js runtime — manage keys with 1-click provider presets, test keys live, edit pools, create/revoke client keys, and test chats in the built-in Playground.
- **Security:** `ADMIN_PASSWORD` login with signed HttpOnly cookie + per-IP brute-force protection (`X-Real-IP`), masked upstream keys in all GET responses, and SHA-256 hashed client API keys.

## Local Development

```bash
export ADMIN_PASSWORD="your-strong-password"
export DATABASE_PATH="./data/gateway.db"
export PORT=8080
cargo run
```

Open `http://127.0.0.1:8080` in your browser.

## Deploy on RustOps (`v2.3+`)

1. Push this repository to GitHub/GitLab and import it in **Projects & Stacks → + New Project** (leave Loopback Port blank so `rustops.toml` applies automatically).
2. In **Project → Environment**, set `ADMIN_PASSWORD` (and optionally `GATEWAY_API_KEY`). `DATABASE_PATH` (`/data/gateway.db`) is provisioned and mounted persistently automatically via `[services.sqlite]`.
3. Click **Deploy Now**. RustOps builds with BuildKit caching, validates `GET /health`, and provisions HTTPS automatically.
