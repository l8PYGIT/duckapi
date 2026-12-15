use crate::config::{is_valid_provider_id, mask_secret, validate_http_url};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone)]
pub struct UpstreamKeyRecord {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub default_model: String,
    pub extra_headers_json: String,
    pub enabled: bool,
    pub cooldown_until: i64,
    pub last_error: Option<String>,
    pub last_status: Option<i64>,
    pub success_count: i64,
    pub error_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl UpstreamKeyRecord {
    pub fn parsed_extra_headers(&self) -> BTreeMap<String, String> {
        serde_json::from_str::<BTreeMap<String, String>>(&self.extra_headers_json).unwrap_or_default()
    }

    pub fn to_public(
        &self,
        now: i64,
        model_cooldowns: Vec<ModelCooldownInfo>,
    ) -> UpstreamKeyPublic {
        let key_rem = (self.cooldown_until - now).max(0);
        let max_model_rem = model_cooldowns
            .iter()
            .map(|m| m.remaining_secs)
            .max()
            .unwrap_or(0);
        UpstreamKeyPublic {
            id: self.id.clone(),
            name: self.name.clone(),
            provider: self.provider.clone(),
            base_url: self.base_url.clone(),
            api_key_masked: mask_secret(&self.api_key),
            has_api_key: !self.api_key.trim().is_empty(),
            default_model: self.default_model.clone(),
            extra_headers: self.parsed_extra_headers(),
            enabled: self.enabled,
            cooldown_until: self.cooldown_until,
            cooldown_remaining_secs: key_rem.max(max_model_rem),
            model_cooldowns,
            last_error: self.last_error.clone(),
            last_status: self.last_status,
            success_count: self.success_count,
            error_count: self.error_count,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelCooldownInfo {
    pub model: String,
    pub remaining_secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpstreamKeyPublic {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub api_key_masked: String,
    pub has_api_key: bool,
    pub default_model: String,
    pub extra_headers: BTreeMap<String, String>,
    pub enabled: bool,
    pub cooldown_until: i64,
    pub cooldown_remaining_secs: i64,
    pub model_cooldowns: Vec<ModelCooldownInfo>,
    pub last_error: Option<String>,
    pub last_status: Option<i64>,
    pub success_count: i64,
    pub error_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateUpstreamKeyInput {
    pub name: String,
    pub provider: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    pub default_model: String,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateUpstreamKeyInput {
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
    pub default_model: String,
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolMemberView {
    pub id: String,
    pub pool_id: String,
    pub upstream_key_id: String,
    pub upstream_key_name: String,
    pub provider: String,
    pub key_default_model: String,
    pub key_enabled: bool,
    pub model_override: Option<String>,
    pub priority: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolWithMembers {
    pub id: String,
    pub name: String,
    pub strategy: String,
    pub enabled: bool,
    pub created_at: i64,
    pub members: Vec<PoolMemberView>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PoolMemberInput {
    pub upstream_key_id: String,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default = "default_priority")]
    pub priority: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertPoolInput {
    pub name: String,
    #[serde(default = "default_strategy")]
    pub strategy: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub members: Vec<PoolMemberInput>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientKeyPublic {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub enabled: bool,
    pub request_count: i64,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestLogEntry {
    pub id: i64,
    pub created_at: i64,
    pub requested_model: String,
    pub pool_name: Option<String>,
    pub upstream_key_name: Option<String>,
    pub provider: Option<String>,
    pub upstream_model: Option<String>,
    pub status: i64,
    pub latency_ms: i64,
    pub stream: bool,
    pub error_summary: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InsertRequestLog {
    pub requested_model: String,
    pub pool_name: Option<String>,
    pub upstream_key_name: Option<String>,
    pub provider: Option<String>,
    pub upstream_model: Option<String>,
    pub status: i64,
    pub latency_ms: i64,
    pub stream: bool,
    pub error_summary: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewStats {
    pub total_keys: usize,
    pub active_keys: usize,
    pub cooling_keys: usize,
    pub total_pools: usize,
    pub total_client_keys: usize,
    pub total_success: i64,
    pub total_errors: i64,
    pub recent_avg_latency_ms: i64,
}

fn default_true() -> bool {
    true
}

fn default_priority() -> i64 {
    100
}

fn default_strategy() -> String {
    "priority".to_string()
}

fn validate_extra_headers(headers: &BTreeMap<String, String>) -> Result<String, String> {
    for (k, v) in headers {
        let kt = k.trim();
        if kt.is_empty() || kt.eq_ignore_ascii_case("authorization") || kt.eq_ignore_ascii_case("content-type") {
            return Err(format!("Invalid or reserved extra header name: '{k}'"));
        }
        if kt.contains('\r') || kt.contains('\n') || v.contains('\r') || v.contains('\n') {
            return Err("Header names and values must not contain CR/LF".into());
        }
    }
    serde_json::to_string(headers).map_err(|e| format!("Invalid extra headers: {e}"))
}

fn validate_pool_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Pool name must be 1..=64 characters".into());
    }
    if trimmed.starts_with("key:") {
        return Err("Pool name cannot start with reserved prefix 'key:'".into());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("Pool name may only contain ASCII letters, digits, '-', '_', '.'".into());
    }
    Ok(trimmed.to_string())
}

fn validate_key_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Key name must be 1..=64 characters".into());
    }
    if trimmed.contains('/') || trimmed.contains(':') {
        return Err("Key name cannot contain '/' or ':'".into());
    }
    Ok(trimmed.to_string())
}

fn map_sqlite_err(err: rusqlite::Error) -> String {
    match &err {
        rusqlite::Error::SqliteFailure(f, _) if f.extended_code == 2067 => {
            "A record with this unique name already exists".to_string()
        }
        rusqlite::Error::SqliteFailure(f, _) if f.extended_code == 787 => {
            "Referenced key or pool does not exist".to_string()
        }
        _ => format!("Database error: {err}"),
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create database directory: {e}"))?;
            }
        }
        let conn = Connection::open(path).map_err(|e| format!("Failed to open SQLite: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("SQLite in-memory failed: {e}"))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS upstream_keys (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                provider TEXT NOT NULL,
                base_url TEXT NOT NULL,
                api_key TEXT NOT NULL,
                default_model TEXT NOT NULL,
                extra_headers_json TEXT NOT NULL DEFAULT '{}',
                enabled INTEGER NOT NULL DEFAULT 1,
                cooldown_until INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                last_status INTEGER,
                success_count INTEGER NOT NULL DEFAULT 0,
                error_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS pools (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                strategy TEXT NOT NULL DEFAULT 'priority',
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS pool_members (
                id TEXT PRIMARY KEY,
                pool_id TEXT NOT NULL REFERENCES pools(id) ON DELETE CASCADE,
                upstream_key_id TEXT NOT NULL REFERENCES upstream_keys(id) ON DELETE CASCADE,
                model_override TEXT,
                priority INTEGER NOT NULL DEFAULT 100,
                enabled INTEGER NOT NULL DEFAULT 1
            );

            CREATE INDEX IF NOT EXISTS idx_pool_members_pool ON pool_members(pool_id);

            CREATE TABLE IF NOT EXISTS client_keys (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                key_prefix TEXT NOT NULL,
                key_hash TEXT NOT NULL UNIQUE,
                enabled INTEGER NOT NULL DEFAULT 1,
                request_count INTEGER NOT NULL DEFAULT 0,
                last_used_at INTEGER,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS request_logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                created_at INTEGER NOT NULL,
                requested_model TEXT NOT NULL,
                pool_name TEXT,
                upstream_key_name TEXT,
                provider TEXT,
                upstream_model TEXT,
                status INTEGER NOT NULL,
                latency_ms INTEGER NOT NULL,
                stream INTEGER NOT NULL DEFAULT 0,
                error_summary TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_request_logs_created ON request_logs(id DESC);
            ",
        )
        .map_err(|e| format!("Failed to initialize SQLite schema: {e}"))?;

        let pool_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM pools", [], |row| row.get(0))
            .map_err(map_sqlite_err)?;

        if pool_count == 0 {
            conn.execute(
                "INSERT INTO pools (id, name, strategy, enabled, created_at) VALUES (?1, 'auto', 'priority', 1, ?2)",
                params![Uuid::new_v4().to_string(), now_unix()],
            )
            .map_err(map_sqlite_err)?;
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, String> {
        self.conn.lock().map_err(|_| "Database lock poisoned".to_string())
    }

    fn row_to_upstream_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<UpstreamKeyRecord> {
        Ok(UpstreamKeyRecord {
            id: row.get(0)?,
            name: row.get(1)?,
            provider: row.get(2)?,
            base_url: row.get(3)?,
            api_key: row.get(4)?,
            default_model: row.get(5)?,
            extra_headers_json: row.get(6)?,
            enabled: row.get::<_, i64>(7)? != 0,
            cooldown_until: row.get(8)?,
            last_error: row.get(9)?,
            last_status: row.get(10)?,
            success_count: row.get(11)?,
            error_count: row.get(12)?,
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
        })
    }

    pub fn list_upstream_keys(&self) -> Result<Vec<UpstreamKeyRecord>, String> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, provider, base_url, api_key, default_model, extra_headers_json,
                        enabled, cooldown_until, last_error, last_status, success_count, error_count,
                        created_at, updated_at
                 FROM upstream_keys
                 ORDER BY created_at ASC, name ASC",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map([], Self::row_to_upstream_key)
            .map_err(map_sqlite_err)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(map_sqlite_err)?);
        }
        Ok(out)
    }

    pub fn get_upstream_key(&self, id: &str) -> Result<Option<UpstreamKeyRecord>, String> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, name, provider, base_url, api_key, default_model, extra_headers_json,
                    enabled, cooldown_until, last_error, last_status, success_count, error_count,
                    created_at, updated_at
             FROM upstream_keys WHERE id = ?1",
            params![id],
            Self::row_to_upstream_key,
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn get_upstream_key_by_name(&self, name: &str) -> Result<Option<UpstreamKeyRecord>, String> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, name, provider, base_url, api_key, default_model, extra_headers_json,
                    enabled, cooldown_until, last_error, last_status, success_count, error_count,
                    created_at, updated_at
             FROM upstream_keys WHERE name = ?1",
            params![name],
            Self::row_to_upstream_key,
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn create_upstream_key(&self, input: CreateUpstreamKeyInput) -> Result<UpstreamKeyRecord, String> {
        let name = validate_key_name(&input.name)?;
        let provider = input.provider.trim().to_lowercase();
        if !is_valid_provider_id(&provider) {
            return Err(format!("Unknown provider: {provider}"));
        }
        let base_url = validate_http_url(&input.base_url)?;
        let default_model = input.default_model.trim().to_string();
        if default_model.is_empty() {
            return Err("Default model cannot be empty".into());
        }
        let api_key = input.api_key.trim().to_string();
        if api_key.is_empty() && !matches!(provider.as_str(), "pollinations" | "custom") {
            return Err("API key is required for this provider".into());
        }
        let extra_headers_json = validate_extra_headers(&input.extra_headers)?;

        let id = Uuid::new_v4().to_string();
        let now = now_unix();
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO upstream_keys (
                id, name, provider, base_url, api_key, default_model, extra_headers_json,
                enabled, cooldown_until, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)",
            params![
                id,
                name,
                provider,
                base_url,
                api_key,
                default_model,
                extra_headers_json,
                if input.enabled { 1 } else { 0 },
                now
            ],
        )
        .map_err(map_sqlite_err)?;

        drop(conn);
        self.get_upstream_key(&id)?
            .ok_or_else(|| "Created key not found".to_string())
    }

    pub fn update_upstream_key(
        &self,
        id: &str,
        input: UpdateUpstreamKeyInput,
    ) -> Result<Option<UpstreamKeyRecord>, String> {
        let existing = match self.get_upstream_key(id)? {
            Some(k) => k,
            None => return Ok(None),
        };
        let name = validate_key_name(&input.name)?;
        let provider = input.provider.trim().to_lowercase();
        if !is_valid_provider_id(&provider) {
            return Err(format!("Unknown provider: {provider}"));
        }
        let base_url = validate_http_url(&input.base_url)?;
        let default_model = input.default_model.trim().to_string();
        if default_model.is_empty() {
            return Err("Default model cannot be empty".into());
        }
        let next_api_key = if input.clear_api_key {
            String::new()
        } else {
            match input.api_key {
                Some(ref raw) if !raw.trim().is_empty() => raw.trim().to_string(),
                _ => existing.api_key.clone(),
            }
        };
        if next_api_key.is_empty() && !matches!(provider.as_str(), "pollinations" | "custom") {
            return Err("API key is required for this provider".into());
        }
        let extra_headers_json = validate_extra_headers(&input.extra_headers)?;

        let conn = self.lock()?;
        conn.execute(
            "UPDATE upstream_keys
             SET name = ?1, provider = ?2, base_url = ?3, api_key = ?4, default_model = ?5,
                 extra_headers_json = ?6, enabled = ?7, updated_at = ?8
             WHERE id = ?9",
            params![
                name,
                provider,
                base_url,
                next_api_key,
                default_model,
                extra_headers_json,
                if input.enabled { 1 } else { 0 },
                now_unix(),
                id
            ],
        )
        .map_err(map_sqlite_err)?;

        drop(conn);
        self.get_upstream_key(id)
    }

    pub fn delete_upstream_key(&self, id: &str) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute("DELETE FROM upstream_keys WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn record_upstream_success(&self, id: &str, status: i64) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE upstream_keys
             SET success_count = success_count + 1,
                 last_status = ?1,
                 last_error = NULL,
                 updated_at = ?2
             WHERE id = ?3",
            params![status, now_unix(), id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn record_upstream_error(
        &self,
        id: &str,
        status: Option<i64>,
        error_msg: &str,
        key_wide_cooldown_until: Option<i64>,
    ) -> Result<(), String> {
        let conn = self.lock()?;
        let now = now_unix();
        if let Some(until) = key_wide_cooldown_until {
            conn.execute(
                "UPDATE upstream_keys
                 SET error_count = error_count + 1,
                     last_status = ?1,
                     last_error = ?2,
                     cooldown_until = CASE WHEN cooldown_until > ?3 THEN cooldown_until ELSE ?3 END,
                     updated_at = ?4
                 WHERE id = ?5",
                params![status, error_msg, until, now, id],
            )
            .map_err(map_sqlite_err)?;
        } else {
            conn.execute(
                "UPDATE upstream_keys
                 SET error_count = error_count + 1,
                     last_status = ?1,
                     last_error = ?2,
                     updated_at = ?3
                 WHERE id = ?4",
                params![status, error_msg, now, id],
            )
            .map_err(map_sqlite_err)?;
        }
        Ok(())
    }

    pub fn reset_key_cooldown(&self, id: &str) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute(
                "UPDATE upstream_keys SET cooldown_until = 0, last_error = NULL, updated_at = ?1 WHERE id = ?2",
                params![now_unix(), id],
            )
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn list_pools(&self) -> Result<Vec<PoolWithMembers>, String> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT id, name, strategy, enabled, created_at FROM pools ORDER BY CASE WHEN name = 'auto' THEN 0 ELSE 1 END, name ASC")
            .map_err(map_sqlite_err)?;
        let pool_rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(map_sqlite_err)?;

        let mut pools = Vec::new();
        for p in pool_rows {
            let (id, name, strategy, enabled, created_at) = p.map_err(map_sqlite_err)?;
            pools.push(PoolWithMembers {
                id,
                name,
                strategy,
                enabled,
                created_at,
                members: Vec::new(),
            });
        }

        let mut mstmt = conn
            .prepare(
                "SELECT pm.id, pm.pool_id, pm.upstream_key_id, uk.name, uk.provider,
                        uk.default_model, uk.enabled, pm.model_override, pm.priority, pm.enabled
                 FROM pool_members pm
                 INNER JOIN upstream_keys uk ON uk.id = pm.upstream_key_id
                 ORDER BY pm.priority ASC, uk.name ASC",
            )
            .map_err(map_sqlite_err)?;

        let member_rows = mstmt
            .query_map([], |row| {
                Ok(PoolMemberView {
                    id: row.get(0)?,
                    pool_id: row.get(1)?,
                    upstream_key_id: row.get(2)?,
                    upstream_key_name: row.get(3)?,
                    provider: row.get(4)?,
                    key_default_model: row.get(5)?,
                    key_enabled: row.get::<_, i64>(6)? != 0,
                    model_override: row.get(7)?,
                    priority: row.get(8)?,
                    enabled: row.get::<_, i64>(9)? != 0,
                })
            })
            .map_err(map_sqlite_err)?;

        for m in member_rows {
            let member = m.map_err(map_sqlite_err)?;
            if let Some(pool) = pools.iter_mut().find(|p| p.id == member.pool_id) {
                pool.members.push(member);
            }
        }

        Ok(pools)
    }

    pub fn get_pool_by_name(&self, name: &str) -> Result<Option<PoolWithMembers>, String> {
        Ok(self.list_pools()?.into_iter().find(|p| p.name == name))
    }

    pub fn create_pool(&self, input: UpsertPoolInput) -> Result<PoolWithMembers, String> {
        let name = validate_pool_name(&input.name)?;
        let strategy = input.strategy.trim().to_lowercase();
        if !matches!(strategy.as_str(), "priority" | "round_robin") {
            return Err("Strategy must be 'priority' or 'round_robin'".into());
        }

        let pool_id = Uuid::new_v4().to_string();
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        tx.execute(
            "INSERT INTO pools (id, name, strategy, enabled, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                pool_id,
                name,
                strategy,
                if input.enabled { 1 } else { 0 },
                now_unix()
            ],
        )
        .map_err(map_sqlite_err)?;

        for member in &input.members {
            let model_override = member
                .model_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            tx.execute(
                "INSERT INTO pool_members (id, pool_id, upstream_key_id, model_override, priority, enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    Uuid::new_v4().to_string(),
                    pool_id,
                    member.upstream_key_id.trim(),
                    model_override,
                    member.priority,
                    if member.enabled { 1 } else { 0 }
                ],
            )
            .map_err(map_sqlite_err)?;
        }

        tx.commit().map_err(map_sqlite_err)?;
        drop(conn);
        self.list_pools()?
            .into_iter()
            .find(|p| p.id == pool_id)
            .ok_or_else(|| "Created pool not found".to_string())
    }

    pub fn update_pool(&self, id: &str, input: UpsertPoolInput) -> Result<Option<PoolWithMembers>, String> {
        let name = validate_pool_name(&input.name)?;
        let strategy = input.strategy.trim().to_lowercase();
        if !matches!(strategy.as_str(), "priority" | "round_robin") {
            return Err("Strategy must be 'priority' or 'round_robin'".into());
        }

        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let affected = tx
            .execute(
                "UPDATE pools SET name = ?1, strategy = ?2, enabled = ?3 WHERE id = ?4",
                params![name, strategy, if input.enabled { 1 } else { 0 }, id],
            )
            .map_err(map_sqlite_err)?;
        if affected == 0 {
            return Ok(None);
        }

        tx.execute("DELETE FROM pool_members WHERE pool_id = ?1", params![id])
            .map_err(map_sqlite_err)?;

        for member in &input.members {
            let model_override = member
                .model_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            tx.execute(
                "INSERT INTO pool_members (id, pool_id, upstream_key_id, model_override, priority, enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    Uuid::new_v4().to_string(),
                    id,
                    member.upstream_key_id.trim(),
                    model_override,
                    member.priority,
                    if member.enabled { 1 } else { 0 }
                ],
            )
            .map_err(map_sqlite_err)?;
        }

        tx.commit().map_err(map_sqlite_err)?;
        drop(conn);
        Ok(self.list_pools()?.into_iter().find(|p| p.id == id))
    }

    pub fn delete_pool(&self, id: &str) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute("DELETE FROM pools WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn list_client_keys(&self) -> Result<Vec<ClientKeyPublic>, String> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, key_prefix, enabled, request_count, last_used_at, created_at
                 FROM client_keys ORDER BY created_at DESC",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ClientKeyPublic {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    key_prefix: row.get(2)?,
                    enabled: row.get::<_, i64>(3)? != 0,
                    request_count: row.get(4)?,
                    last_used_at: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })
            .map_err(map_sqlite_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(map_sqlite_err)?);
        }
        Ok(out)
    }

    pub fn create_client_key(
        &self,
        name: &str,
        key_prefix: &str,
        key_hash: &str,
    ) -> Result<ClientKeyPublic, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > 64 {
            return Err("Client key name must be 1..=64 characters".into());
        }
        let id = Uuid::new_v4().to_string();
        let now = now_unix();
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO client_keys (id, name, key_prefix, key_hash, enabled, request_count, created_at)
             VALUES (?1, ?2, ?3, ?4, 1, 0, ?5)",
            params![id, trimmed, key_prefix, key_hash, now],
        )
        .map_err(map_sqlite_err)?;

        Ok(ClientKeyPublic {
            id,
            name: trimmed.to_string(),
            key_prefix: key_prefix.to_string(),
            enabled: true,
            request_count: 0,
            last_used_at: None,
            created_at: now,
        })
    }

    pub fn toggle_client_key(&self, id: &str, enabled: bool) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute(
                "UPDATE client_keys SET enabled = ?1 WHERE id = ?2",
                params![if enabled { 1 } else { 0 }, id],
            )
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn delete_client_key(&self, id: &str) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute("DELETE FROM client_keys WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn verify_and_touch_client_key_hash(&self, key_hash: &str) -> Result<bool, String> {
        let conn = self.lock()?;
        let affected = conn
            .execute(
                "UPDATE client_keys SET request_count = request_count + 1, last_used_at = ?1
                 WHERE key_hash = ?2 AND enabled = 1",
                params![now_unix(), key_hash],
            )
            .map_err(map_sqlite_err)?;
        Ok(affected > 0)
    }

    pub fn insert_request_log(&self, entry: InsertRequestLog) -> Result<(), String> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO request_logs (
                created_at, requested_model, pool_name, upstream_key_name, provider,
                upstream_model, status, latency_ms, stream, error_summary
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                now_unix(),
                entry.requested_model,
                entry.pool_name,
                entry.upstream_key_name,
                entry.provider,
                entry.upstream_model,
                entry.status,
                entry.latency_ms,
                if entry.stream { 1 } else { 0 },
                entry.error_summary,
            ],
        )
        .map_err(map_sqlite_err)?;

        conn.execute(
            "DELETE FROM request_logs WHERE id NOT IN (SELECT id FROM request_logs ORDER BY id DESC LIMIT 200)",
            [],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn list_recent_logs(&self, limit: usize) -> Result<Vec<RequestLogEntry>, String> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, created_at, requested_model, pool_name, upstream_key_name, provider,
                        upstream_model, status, latency_ms, stream, error_summary
                 FROM request_logs
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(RequestLogEntry {
                    id: row.get(0)?,
                    created_at: row.get(1)?,
                    requested_model: row.get(2)?,
                    pool_name: row.get(3)?,
                    upstream_key_name: row.get(4)?,
                    provider: row.get(5)?,
                    upstream_model: row.get(6)?,
                    status: row.get(7)?,
                    latency_ms: row.get(8)?,
                    stream: row.get::<_, i64>(9)? != 0,
                    error_summary: row.get(10)?,
                })
            })
            .map_err(map_sqlite_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(map_sqlite_err)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_auto_pool_and_preserves_secret_on_edit() {
        let db = Db::open_in_memory().unwrap();
        let pools = db.list_pools().unwrap();
        assert_eq!(pools.len(), 1);
        assert_eq!(pools[0].name, "auto");

        let created = db
            .create_upstream_key(CreateUpstreamKeyInput {
                name: "groq-1".into(),
                provider: "groq".into(),
                base_url: "https://api.groq.com/openai/v1".into(),
                api_key: "gsk_super_secret_1234".into(),
                default_model: "llama-3.3-70b-versatile".into(),
                extra_headers: BTreeMap::new(),
                enabled: true,
            })
            .unwrap();
        assert_eq!(created.api_key, "gsk_super_secret_1234");

        // Update with empty api_key -> preserves original secret
        let updated = db
            .update_upstream_key(
                &created.id,
                UpdateUpstreamKeyInput {
                    name: "groq-1-renamed".into(),
                    provider: "groq".into(),
                    base_url: "https://api.groq.com/openai/v1".into(),
                    api_key: Some("".into()),
                    clear_api_key: false,
                    default_model: "llama-3.1-8b-instant".into(),
                    extra_headers: BTreeMap::new(),
                    enabled: true,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(updated.api_key, "gsk_super_secret_1234");
        assert_eq!(updated.default_model, "llama-3.1-8b-instant");

        // Public projection masks secret
        let public = updated.to_public(now_unix(), vec![]);
        assert_eq!(public.api_key_masked, "gsk_••••1234");
    }

    #[test]
    fn prunes_request_logs_to_200_rows() {
        let db = Db::open_in_memory().unwrap();
        for i in 0..215 {
            db.insert_request_log(InsertRequestLog {
                requested_model: format!("m-{i}"),
                pool_name: Some("auto".into()),
                upstream_key_name: Some("k1".into()),
                provider: Some("groq".into()),
                upstream_model: Some("llama".into()),
                status: 200,
                latency_ms: 42,
                stream: false,
                error_summary: None,
            })
            .unwrap();
        }
        let logs = db.list_recent_logs(250).unwrap();
        assert_eq!(logs.len(), 200);
        assert_eq!(logs[0].requested_model, "m-214");
    }

    #[test]
    fn pool_members_cascade_when_key_deleted() {
        let db = Db::open_in_memory().unwrap();
        let k = db
            .create_upstream_key(CreateUpstreamKeyInput {
                name: "gemini-1".into(),
                provider: "gemini".into(),
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                api_key: "AIza_secret_key_9999".into(),
                default_model: "gemini-2.5-flash".into(),
                extra_headers: BTreeMap::new(),
                enabled: true,
            })
            .unwrap();
        let pool = db
            .create_pool(UpsertPoolInput {
                name: "fast".into(),
                strategy: "round_robin".into(),
                enabled: true,
                members: vec![PoolMemberInput {
                    upstream_key_id: k.id.clone(),
                    model_override: Some("gemini-2.5-flash-lite".into()),
                    priority: 10,
                    enabled: true,
                }],
            })
            .unwrap();
        assert_eq!(pool.members.len(), 1);
        assert!(db.delete_upstream_key(&k.id).unwrap());
        let refreshed = db.get_pool_by_name("fast").unwrap().unwrap();
        assert!(refreshed.members.is_empty());
    }
}
