<p align="center">
  <img src="assets/banner.svg" alt="DuckAPI — Rust Multi-Provider OpenAI-Compatible LLM Pool Gateway" width="100%" />
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-Axum%200.8-DEA584?style=flat-square&logo=rust&logoColor=white" alt="Rust Axum" />
  <img src="https://img.shields.io/badge/API-OpenAI%20Compatible-22C55E?style=flat-square&logo=openai&logoColor=white" alt="OpenAI Compatible" />
  <img src="https://img.shields.io/badge/Database-Bundled%20SQLite%20WAL-38BDF8?style=flat-square&logo=sqlite&logoColor=white" alt="SQLite WAL" />
  <img src="https://img.shields.io/badge/Deploy-RustOps%20v2.3%2B%20Ready-F59E0B?style=flat-square&logo=docker&logoColor=white" alt="RustOps Ready" />
  <img src="https://img.shields.io/badge/UI-Embedded%20Persian%20RTL-A855F7?style=flat-square" alt="Embedded Persian RTL Panel" />
</p>

<p align="center">
  <a href="#-quick-install-one-liner">One-Line Install</a> •
  <a href="#-deploy-with-rustops-recommended">Deploy on RustOps</a> •
  <a href="#-features">Features</a> •
  <a href="#-routing--failover">Routing & Failover</a> •
  <a href="#-api-usage">API Usage</a> •
  <a href="#-configuration">Configuration</a>
</p>

---

**DuckAPI** is a lightweight, single-binary **Rust** gateway and embedded **Persian RTL web panel** that combines multiple API keys across multiple AI providers (**Groq**, **Google Gemini**, **OpenRouter**, **Cloudflare Workers AI**, **Pollinations.ai**, and any **Custom OpenAI-compatible** endpoint) behind one unified OpenAI API (`/v1/chat/completions`, `/v1/models`).

Point **OpenWebUI**, Telegram bots, coding assistants, or any OpenAI SDK to one Base URL — DuckAPI handles key rotation, cross-provider virtual pools, `429` cooldowns, and transparent failover with a ~20–30 MB RAM footprint and zero Node.js runtime.

---

## ✨ Features

- **Single-Binary Rust & Tiny Footprint:** Built with `axum`, `reqwest` (`rustls`), and bundled `rusqlite` (SQLite WAL). The web panel is embedded directly into the binary — zero Node.js or external DB server required.
- **Multi-Provider & Multi-Key Pools:** Combine multiple keys from the same or completely different providers under virtual model aliases (`auto`, `fast`, `smart`) with **Priority + Failover** or **Round-Robin** balancing.
- **Smart Two-Tier Cooldowns:**
  - `429` rate limits cool down only `(key, model)` — respecting `Retry-After` so the same key can still fail over to a secondary model in a pool (e.g., `gemini-2.5-flash` → `gemini-2.5-flash-lite`).
  - `401`/`403` and `5xx`/network errors apply a key-wide cooldown and immediately skip remaining members using that key.
  - `404` model-not-found errors never poison healthy keys.
- **Full OpenAI Compatibility & SSE Streaming:** Preserves arbitrary OpenAI parameters (`temperature`, `tools`, `response_format`, `max_tokens`, etc.) and streams SSE transparently with `X-Accel-Buffering: no`.
- **Lightweight Embedded Persian RTL Web Panel (`/`):**
  - 3-step onboarding checklist & built-in **Live Playground** (`Ctrl+Enter`, streaming SSE, sample prompts, exact route & latency badges).
  - **Batch key entry** (*Save & Add Another*), 1-click provider presets, live **Test Key / Test All**, filter chips, and cooldown timers with 1-click reset.
  - **Visual Pool Builder** with *Add All Active Keys* and `↑`/`↓` priority reordering.
  - **Client API Key Manager** (one-time reveal, SHA-256 hashed storage) with auto-populated `cURL`, Python, JS, and OpenWebUI snippets.
- **Security by Default:** Constant-time `ADMIN_PASSWORD` check, HMAC-SHA256 `HttpOnly` session cookies, per-IP login brute-force throttling (`X-Real-IP`-aware behind Nginx), strictly masked upstream keys on all GET responses, and secret-redacted error summaries.

---

## 🧭 Architecture

```mermaid
flowchart LR
    C["OpenAI Clients<br/>(OpenWebUI, Bots, SDKs)"] -->|Bearer Client Key| GW["DuckAPI Gateway<br/>(Rust / Axum)"]
    A["Admin Browser"] -->|HttpOnly Session| UI["Embedded Web Panel<br/>(Persian RTL)"]
    UI --> DB[("SQLite WAL<br/>/data/gateway.db")]
    GW --> DB
    GW -->|Priority / Round-Robin<br/>+ Cooldown Failover| P1["Groq Keys"]
    GW --> P2["Google Gemini Keys"]
    GW --> P3["OpenRouter Keys"]
    GW --> P4["Cloudflare / Custom"]
```

---

## ⚡ Quick Install (One-Liner)

Requires **Docker** and **Git** on Linux (auto-generates a strong `ADMIN_PASSWORD` if not supplied, mounts a persistent `duckapi_data` SQLite volume, and binds safely to `127.0.0.1:8080`):

```bash
curl -fsSL https://raw.githubusercontent.com/l8PYGIT/duckapi/main/install.sh | bash
```

With custom port, password, or LAN bind:

```bash
PORT=8080 BIND_ADDR=0.0.0.0 ADMIN_PASSWORD="your-strong-password" \
  curl -fsSL https://raw.githubusercontent.com/l8PYGIT/duckapi/main/install.sh | bash
```

> **Note:** Until this repository is switched to **Public**, GitHub requires authentication to fetch `raw.githubusercontent.com`. Once public, the one-liner works directly on any server.

---

## 🚀 Deploy with RustOps (Recommended)

DuckAPI ships **100% ready for [RustOps](https://github.com/l8PYGIT/RustOps) `v2.3+`** via [rustops.toml](rustops.toml) and a BuildKit-cached multi-stage [Dockerfile](Dockerfile):

- **Zero-config persistent SQLite:** `[services.sqlite]` mounts a dedicated named volume (`rustops_sqlite_duckapi`) at `/data/gateway.db` and injects `DATABASE_PATH` automatically so your keys and pools survive every immutable release deploy and rollback.
- **VPS-friendly BuildKit caching:** Scoped target cache (`id=duckapi-target`), `CARGO_BUILD_JOBS=2`, and `CARGO_NET_RETRY=5` for smooth builds on 2 vCPU / 4 GiB VPS hosts.
- **Automatic healthchecks & rollback:** Verified via `GET /health` with `rollback_on_failure = true`.

### 3-Step RustOps Deploy
1. Go to **Projects & Stacks → + New Project**, select your **Saved Git Credential**, and **Import** this repository (leave **Loopback Port** empty so `rustops.toml` applies automatically).
2. Open **Project → Environment → Bulk .env Editor** and set:
   ```env
   ADMIN_PASSWORD=replace-with-a-strong-password
   ```
   *(Optional: set `GATEWAY_API_KEY` if you also want a static env Bearer token in addition to panel-managed Client Keys. `DATABASE_PATH` is injected automatically by RustOps.)*
3. Click **Deploy Now** — RustOps builds the image, runs the `/health` check, provisions HTTPS if Auto-Subdomain is enabled, and lets you schedule automated SQLite backups under **Infrastructure → Databases** (`/databases`) and **Cron Jobs** (`/cron`).

---

## 🔌 Built-in Provider Presets

| Provider | OpenAI-Compatible Base URL | Example Model | Free Tier |
| :--- | :--- | :--- | :---: |
| **Groq** | `https://api.groq.com/openai/v1` | `llama-3.3-70b-versatile` | ✅ |
| **Google Gemini (AI Studio)** | `https://generativelanguage.googleapis.com/v1beta/openai` | `gemini-2.5-flash` | ✅ |
| **OpenRouter** | `https://openrouter.ai/api/v1` | `openrouter/free` | ✅ |
| **Cloudflare Workers AI** | `https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/v1` | `@cf/meta/llama-3.3-70b-instruct-fp8` | ✅ |
| **Pollinations.ai** | `https://text.pollinations.ai/openai` | `openai` | ✅ (key optional) |
| **Custom** | Any OpenAI-compatible URL (Ollama, vLLM, Together, etc.) | User defined | — |

---

## 🔀 Routing & Failover

Every `POST /v1/chat/completions` resolves `model` in deterministic order:

1. **Virtual Pool (`auto`, `fast`, …):** Matches an enabled pool name. *(If `auto` has no manual members, it automatically pools all enabled keys across all providers.)*
2. **Direct Key (`key:<name>` or `key:<name>/<model>`):** Targets one specific upstream key with an optional model override.
3. **Exact Default Model:** Matches keys whose `default_model` equals `model` verbatim (preserving slugs with `/` such as `openrouter/free` or `@cf/meta/llama-3.3-70b-instruct-fp8`).
4. **Provider Prefix (`<provider>:<model>`):** Rotates across all enabled keys of that built-in provider (e.g., `groq:llama-3.1-8b-instant`, `openrouter:meta-llama/llama-3.3-70b-instruct:free`).

Every successful response includes non-sensitive routing headers:
`X-Gateway-Provider`, `X-Gateway-Key`, and `X-Gateway-Model`.

---

## 💻 API Usage

### cURL
```bash
curl https://duckapi.example.com/v1/chat/completions \
  -H "Authorization: Bearer YOUR_GATEWAY_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "auto",
    "messages": [{"role": "user", "content": "Hello!"}],
    "stream": true
  }'
```

### Python (`openai` SDK)
```python
from openai import OpenAI

client = OpenAI(
    base_url="https://duckapi.example.com/v1",
    api_key="YOUR_GATEWAY_KEY",
)

resp = client.chat.completions.create(
    model="auto",
    messages=[{"role": "user", "content": "Explain Rust ownership in one sentence."}],
)
print(resp.choices[0].message.content)
```

### OpenWebUI / Cursor / Continue
- **Base URL:** `https://duckapi.example.com/v1`
- **API Key:** Create a client key in the **کلیدهای API و اتصال** tab (or use `GATEWAY_API_KEY`).
- **Models:** Discovered automatically from `GET /v1/models`.

---

## ⚙️ Configuration

| Variable | Required | Default | Description |
| :--- | :---: | :--- | :--- |
| `ADMIN_PASSWORD` | **Yes** | — | Admin web panel password & HMAC session signing seed. |
| `DATABASE_PATH` | **Yes** | `./data/gateway.db` | SQLite database path (auto-injected as `/data/gateway.db` on RustOps). |
| `PORT` | No | `8080` | HTTP listen port (`0.0.0.0:${PORT}`). |
| `GATEWAY_API_KEY` | No | — | Optional static Bearer key always accepted on `/v1/*`. |
| `RUST_LOG` | No | `info` | Tracing filter level (`info`, `debug`, `warn`). |

---

## 🛠 Local Development & Testing

```bash
export ADMIN_PASSWORD="dev-password"
export DATABASE_PATH="./data/gateway.db"
export PORT=8080

cargo run
```

Run the full test suite (unit + end-to-end mock upstream failover/SSE tests) and strict linter:

```bash
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```
