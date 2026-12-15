use crate::config::{is_builtin_non_custom_provider, validate_http_url};
use crate::db::{now_unix, Db, InsertRequestLog, ModelCooldownInfo, UpstreamKeyRecord};
use axum::body::Body;
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::TryStreamExt;
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_FAILOVER_ATTEMPTS: usize = 6;
const UPSTREAM_HEADER_TIMEOUT: Duration = Duration::from_secs(60);
const TEST_KEY_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct RouteCandidate {
    pub key: UpstreamKeyRecord,
    pub upstream_model: String,
    pub priority: i64,
}

#[derive(Debug, Clone)]
pub struct ResolvedRoute {
    pub candidates: Vec<RouteCandidate>,
    pub strategy: String,
    pub pool_name: Option<String>,
    pub cursor_key: String,
    pub is_pool: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct KeyTestResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub latency_ms: i64,
    pub reply_preview: Option<String>,
    pub error: Option<String>,
}

pub struct GatewayRouter {
    db: Db,
    client: Client,
    cursors: Mutex<HashMap<String, Arc<AtomicUsize>>>,
    model_cooldowns: Mutex<HashMap<(String, String), i64>>,
}

impl GatewayRouter {
    pub fn new(db: Db) -> Result<Self, String> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent("duckapi-gateway/0.1")
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        Ok(Self {
            db,
            client,
            cursors: Mutex::new(HashMap::new()),
            model_cooldowns: Mutex::new(HashMap::new()),
        })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    fn next_cursor(&self, key: &str) -> usize {
        let counter = {
            let mut map = self.cursors.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(key.to_string())
                .or_insert_with(|| Arc::new(AtomicUsize::new(0)))
                .clone()
        };
        counter.fetch_add(1, Ordering::Relaxed)
    }

    pub fn set_model_cooldown(&self, key_id: &str, model: &str, until: i64) {
        let mut map = self.model_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map
            .entry((key_id.to_string(), model.to_string()))
            .or_insert(0);
        if until > *entry {
            *entry = until;
        }
    }

    pub fn get_model_cooldown_until(&self, key_id: &str, model: &str) -> i64 {
        let map = self.model_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&(key_id.to_string(), model.to_string()))
            .copied()
            .unwrap_or(0)
    }

    pub fn effective_cooldown_until(&self, key: &UpstreamKeyRecord, model: &str) -> i64 {
        key.cooldown_until
            .max(self.get_model_cooldown_until(&key.id, model))
    }

    pub fn active_model_cooldowns_for_key(&self, key_id: &str, now: i64) -> Vec<ModelCooldownInfo> {
        let mut map = self.model_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, until| *until > now);
        let mut out: Vec<ModelCooldownInfo> = map
            .iter()
            .filter(|((kid, _), until)| kid == key_id && **until > now)
            .map(|((_, model), until)| ModelCooldownInfo {
                model: model.clone(),
                remaining_secs: (*until - now).max(0),
            })
            .collect();
        out.sort_by(|a, b| a.model.cmp(&b.model));
        out
    }

    pub fn clear_key_cooldowns(&self, key_id: &str) -> Result<bool, String> {
        {
            let mut map = self.model_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
            map.retain(|(kid, _), _| kid != key_id);
        }
        self.db.reset_key_cooldown(key_id)
    }

    pub fn resolve_route(&self, requested_model: &str) -> Result<Option<ResolvedRoute>, String> {
        let model = requested_model.trim();
        if model.is_empty() {
            return Ok(None);
        }

        let all_keys = self.db.list_upstream_keys()?;
        let key_map: HashMap<&str, &UpstreamKeyRecord> =
            all_keys.iter().map(|k| (k.id.as_str(), k)).collect();

        // Rule 1: Exact match on enabled pool name
        if let Some(pool) = self.db.get_pool_by_name(model)? {
            if pool.enabled {
                let mut candidates = Vec::new();
                if pool.members.is_empty() && pool.name == "auto" {
                    for k in all_keys.iter().filter(|k| k.enabled) {
                        candidates.push(RouteCandidate {
                            key: k.clone(),
                            upstream_model: k.default_model.clone(),
                            priority: 100,
                        });
                    }
                } else {
                    for m in pool.members.iter().filter(|m| m.enabled) {
                        if let Some(k) = key_map.get(m.upstream_key_id.as_str()) {
                            if k.enabled {
                                let target_model = m
                                    .model_override
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(&k.default_model)
                                    .to_string();
                                candidates.push(RouteCandidate {
                                    key: (*k).clone(),
                                    upstream_model: target_model,
                                    priority: m.priority,
                                });
                            }
                        }
                    }
                }
                return Ok(Some(ResolvedRoute {
                    candidates,
                    strategy: pool.strategy,
                    pool_name: Some(pool.name.clone()),
                    cursor_key: format!("pool:{}", pool.name),
                    is_pool: true,
                }));
            }
        }

        // Rule 2: Direct key match -> key:<name> or key:<name>/<model_override>
        if let Some(rest) = model.strip_prefix("key:") {
            let (key_name, override_model) = match rest.split_once('/') {
                Some((kn, ov)) => (kn.trim(), Some(ov.trim()).filter(|s| !s.is_empty())),
                None => (rest.trim(), None),
            };
            if let Some(k) = self.db.get_upstream_key_by_name(key_name)? {
                if k.enabled {
                    let target = override_model
                        .map(str::to_string)
                        .unwrap_or_else(|| k.default_model.clone());
                    return Ok(Some(ResolvedRoute {
                        candidates: vec![RouteCandidate {
                            key: k,
                            upstream_model: target,
                            priority: 100,
                        }],
                        strategy: "priority".to_string(),
                        pool_name: None,
                        cursor_key: format!("key:{key_name}"),
                        is_pool: false,
                    }));
                }
            }
            return Ok(None);
        }

        // Rule 3: Exact match on any enabled key's default_model (preserves slugs like openrouter/free)
        let exact_model_keys: Vec<RouteCandidate> = all_keys
            .iter()
            .filter(|k| k.enabled && k.default_model == model)
            .map(|k| RouteCandidate {
                key: k.clone(),
                upstream_model: k.default_model.clone(),
                priority: 100,
            })
            .collect();
        if !exact_model_keys.is_empty() {
            return Ok(Some(ResolvedRoute {
                candidates: exact_model_keys,
                strategy: "round_robin".to_string(),
                pool_name: None,
                cursor_key: format!("model:{model}"),
                is_pool: false,
            }));
        }

        // Rule 4: Provider-prefixed <provider>:<model> (excluding 'custom')
        if let Some((provider, upstream_model)) = model.split_once(':') {
            let prov = provider.trim().to_lowercase();
            let target = upstream_model.trim();
            if is_builtin_non_custom_provider(&prov) && !target.is_empty() {
                let prov_keys: Vec<RouteCandidate> = all_keys
                    .iter()
                    .filter(|k| k.enabled && k.provider == prov)
                    .map(|k| RouteCandidate {
                        key: k.clone(),
                        upstream_model: target.to_string(),
                        priority: 100,
                    })
                    .collect();
                if !prov_keys.is_empty() {
                    return Ok(Some(ResolvedRoute {
                        candidates: prov_keys,
                        strategy: "round_robin".to_string(),
                        pool_name: None,
                        cursor_key: format!("provider:{prov}:{target}"),
                        is_pool: false,
                    }));
                }
            }
        }

        Ok(None)
    }

    fn order_candidates(&self, route: &ResolvedRoute, healthy: Vec<RouteCandidate>) -> Vec<RouteCandidate> {
        if healthy.len() <= 1 {
            return healthy;
        }
        if route.strategy == "round_robin" {
            let mut v = healthy;
            let offset = self.next_cursor(&route.cursor_key) % v.len();
            v.rotate_left(offset);
            return v;
        }

        // Priority strategy: group by priority ASC, rotate within same priority tier
        let mut tiers: BTreeMap<i64, Vec<RouteCandidate>> = BTreeMap::new();
        for c in healthy {
            tiers.entry(c.priority).or_default().push(c);
        }
        let mut ordered = Vec::new();
        for (prio, mut group) in tiers {
            if group.len() > 1 {
                let offset = self.next_cursor(&format!("{}:p{}", route.cursor_key, prio)) % group.len();
                group.rotate_left(offset);
            }
            ordered.extend(group);
        }
        ordered
    }

    pub fn list_openai_models(&self) -> Result<Value, String> {
        let now = now_unix();
        let pools = self.db.list_pools()?;
        let keys = self.db.list_upstream_keys()?;

        let mut seen = HashSet::new();
        let mut data = Vec::new();

        for p in pools.into_iter().filter(|p| p.enabled) {
            if seen.insert(p.name.clone()) {
                data.push(json!({
                    "id": p.name,
                    "object": "model",
                    "created": p.created_at,
                    "owned_by": "pool"
                }));
            }
        }

        for k in keys.iter().filter(|k| k.enabled) {
            let direct_id = format!("key:{}", k.name);
            if seen.insert(direct_id.clone()) {
                data.push(json!({
                    "id": direct_id,
                    "object": "model",
                    "created": k.created_at,
                    "owned_by": k.provider
                }));
            }
        }

        for k in keys.iter().filter(|k| k.enabled && is_builtin_non_custom_provider(&k.provider)) {
            let prov_id = format!("{}:{}", k.provider, k.default_model);
            if seen.insert(prov_id.clone()) {
                data.push(json!({
                    "id": prov_id,
                    "object": "model",
                    "created": now,
                    "owned_by": k.provider
                }));
            }
        }

        Ok(json!({
            "object": "list",
            "data": data
        }))
    }

    pub async fn chat_completions(&self, mut payload: Map<String, Value>) -> Response {
        let started = Instant::now();
        let requested_model = match payload
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(m) => m.to_string(),
            None => {
                return openai_error(
                    StatusCode::BAD_REQUEST,
                    "Field 'model' is required and must be a non-empty string",
                    "invalid_request_error",
                    "missing_model",
                );
            }
        };

        let is_stream = payload
            .get("stream")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let route = match self.resolve_route(&requested_model) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return openai_error(
                    StatusCode::NOT_FOUND,
                    &format!("Model or pool '{requested_model}' was not found or has no enabled keys"),
                    "invalid_request_error",
                    "model_not_found",
                );
            }
            Err(e) => {
                return openai_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &e,
                    "server_error",
                    "db_error",
                );
            }
        };

        if route.candidates.is_empty() {
            return openai_error(
                StatusCode::SERVICE_UNAVAILABLE,
                &format!("No enabled upstream keys are available for '{requested_model}'"),
                "server_error",
                "no_upstream_keys",
            );
        }

        let now = now_unix();
        let mut healthy = Vec::new();
        let mut min_cooldown_wait: Option<i64> = None;

        for c in route.candidates.iter() {
            let until = self.effective_cooldown_until(&c.key, &c.upstream_model);
            if until > now {
                let wait = (until - now).max(1);
                min_cooldown_wait = Some(match min_cooldown_wait {
                    Some(prev) => prev.min(wait),
                    None => wait,
                });
            } else {
                healthy.push(c.clone());
            }
        }

        if healthy.is_empty() {
            let wait_secs = min_cooldown_wait.unwrap_or(30);
            let _ = self.db.insert_request_log(InsertRequestLog {
                requested_model: requested_model.clone(),
                pool_name: route.pool_name.clone(),
                upstream_key_name: None,
                provider: None,
                upstream_model: None,
                status: 429,
                latency_ms: started.elapsed().as_millis() as i64,
                stream: is_stream,
                error_summary: Some(format!("All keys in cooldown ({wait_secs}s)")),
            });
            let mut resp = openai_error(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("All upstream keys for '{requested_model}' are currently in cooldown. Retry after {wait_secs}s."),
                "rate_limit_error",
                "all_keys_cooling",
            );
            if let Ok(hv) = HeaderValue::from_str(&wait_secs.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, hv);
            }
            return resp;
        }

        let ordered = self.order_candidates(&route, healthy);
        let mut skipped_key_ids: HashSet<String> = HashSet::new();
        let mut attempts = 0usize;
        let mut last_error_msg = String::from("All upstream attempts failed");
        let mut saw_429 = false;
        let mut saw_non_429 = false;

        for candidate in ordered {
            if attempts >= MAX_FAILOVER_ATTEMPTS {
                break;
            }
            if skipped_key_ids.contains(&candidate.key.id) {
                continue;
            }
            attempts += 1;

            let attempt_started = Instant::now();
            let base = match validate_http_url(&candidate.key.base_url) {
                Ok(u) => u,
                Err(e) => {
                    let _ = self.db.record_upstream_error(
                        &candidate.key.id,
                        None,
                        &sanitize_error(&e, &candidate.key.api_key),
                        Some(now_unix() + 60),
                    );
                    skipped_key_ids.insert(candidate.key.id.clone());
                    saw_non_429 = true;
                    last_error_msg = e;
                    continue;
                }
            };

            let endpoint = format!("{base}/chat/completions");
            payload.insert(
                "model".to_string(),
                Value::String(candidate.upstream_model.clone()),
            );

            let mut req_builder = self
                .client
                .post(&endpoint)
                .header(header::CONTENT_TYPE, "application/json");
            if !candidate.key.api_key.trim().is_empty() {
                req_builder = req_builder.bearer_auth(candidate.key.api_key.trim());
            }
            for (hk, hv) in candidate.key.parsed_extra_headers() {
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(hk.as_bytes()),
                    HeaderValue::from_str(&hv),
                ) {
                    req_builder = req_builder.header(name, val);
                }
            }

            let send_res = tokio::time::timeout(
                UPSTREAM_HEADER_TIMEOUT,
                req_builder.json(&payload).send(),
            )
            .await;

            let upstream_resp = match send_res {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let msg = sanitize_error(&format!("Upstream network error: {e}"), &candidate.key.api_key);
                    let _ = self.db.record_upstream_error(
                        &candidate.key.id,
                        None,
                        &msg,
                        Some(now_unix() + 30),
                    );
                    skipped_key_ids.insert(candidate.key.id.clone());
                    saw_non_429 = true;
                    last_error_msg = msg;
                    continue;
                }
                Err(_) => {
                    let msg = "Upstream header timeout (60s)".to_string();
                    let _ = self.db.record_upstream_error(
                        &candidate.key.id,
                        Some(504),
                        &msg,
                        Some(now_unix() + 30),
                    );
                    skipped_key_ids.insert(candidate.key.id.clone());
                    saw_non_429 = true;
                    last_error_msg = msg;
                    continue;
                }
            };

            let status = upstream_resp.status();
            let status_u16 = status.as_u16();
            let content_type = upstream_resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();

            if status.is_success() {
                let latency_ms = attempt_started.elapsed().as_millis() as i64;
                let _ = self
                    .db
                    .record_upstream_success(&candidate.key.id, status_u16 as i64);
                let _ = self.db.insert_request_log(InsertRequestLog {
                    requested_model: requested_model.clone(),
                    pool_name: route.pool_name.clone(),
                    upstream_key_name: Some(candidate.key.name.clone()),
                    provider: Some(candidate.key.provider.clone()),
                    upstream_model: Some(candidate.upstream_model.clone()),
                    status: status_u16 as i64,
                    latency_ms,
                    stream: is_stream,
                    error_summary: None,
                });

                let axum_status =
                    StatusCode::from_u16(status_u16).unwrap_or(StatusCode::OK);
                let mut builder = Response::builder().status(axum_status);
                if let Ok(hv) = HeaderValue::from_str(&candidate.key.provider) {
                    builder = builder.header("x-gateway-provider", hv);
                }
                if let Ok(hv) = HeaderValue::from_str(&candidate.key.name) {
                    builder = builder.header("x-gateway-key", hv);
                }
                if let Ok(hv) = HeaderValue::from_str(&candidate.upstream_model) {
                    builder = builder.header("x-gateway-model", hv);
                }

                if is_stream || content_type.contains("text/event-stream") {
                    let stream_body = Body::from_stream(
                        upstream_resp
                            .bytes_stream()
                            .map_err(std::io::Error::other),
                    );
                    return builder
                        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
                        .header(header::CACHE_CONTROL, "no-cache")
                        .header("x-accel-buffering", "no")
                        .body(stream_body)
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                } else {
                    let bytes = upstream_resp.bytes().await.unwrap_or_default();
                    return builder
                        .header(header::CONTENT_TYPE, content_type)
                        .body(Body::from(bytes))
                        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
                }
            }

            // Non-2xx upstream response
            let retry_after_header = upstream_resp
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let err_bytes = upstream_resp.bytes().await.unwrap_or_default();
            let raw_err_text = String::from_utf8_lossy(&err_bytes).to_string();
            let clean_err = sanitize_error(&raw_err_text, &candidate.key.api_key);
            let summary = if clean_err.is_empty() {
                format!("HTTP {status_u16}")
            } else {
                format!("HTTP {status_u16}: {clean_err}")
            };

            let is_retryable = matches!(status_u16, 401 | 403 | 408 | 429 | 500..=599)
                || (status_u16 == 404 && route.is_pool);

            if is_retryable {
                let now_err = now_unix();
                match status_u16 {
                    429 => {
                        let secs = parse_retry_after(retry_after_header.as_deref()).unwrap_or(60);
                        self.set_model_cooldown(
                            &candidate.key.id,
                            &candidate.upstream_model,
                            now_err + secs,
                        );
                        let _ = self.db.record_upstream_error(
                            &candidate.key.id,
                            Some(429),
                            &summary,
                            None,
                        );
                        saw_429 = true;
                    }
                    401 | 403 => {
                        let _ = self.db.record_upstream_error(
                            &candidate.key.id,
                            Some(status_u16 as i64),
                            &summary,
                            Some(now_err + 300),
                        );
                        skipped_key_ids.insert(candidate.key.id.clone());
                        saw_non_429 = true;
                    }
                    404 => {
                        // Pool member bad model: never poison key-wide cooldown!
                        let _ = self.db.record_upstream_error(
                            &candidate.key.id,
                            Some(404),
                            &summary,
                            None,
                        );
                        saw_non_429 = true;
                    }
                    _ => {
                        let _ = self.db.record_upstream_error(
                            &candidate.key.id,
                            Some(status_u16 as i64),
                            &summary,
                            Some(now_err + 30),
                        );
                        skipped_key_ids.insert(candidate.key.id.clone());
                        saw_non_429 = true;
                    }
                }
                last_error_msg = summary;
                continue;
            }

            // Non-retryable 4xx (e.g. 400, 413, 422, or direct 404): no cooldown, pass through
            let _ = self.db.insert_request_log(InsertRequestLog {
                requested_model: requested_model.clone(),
                pool_name: route.pool_name.clone(),
                upstream_key_name: Some(candidate.key.name.clone()),
                provider: Some(candidate.key.provider.clone()),
                upstream_model: Some(candidate.upstream_model.clone()),
                status: status_u16 as i64,
                latency_ms: attempt_started.elapsed().as_millis() as i64,
                stream: is_stream,
                error_summary: Some(summary.clone()),
            });

            let axum_status =
                StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_REQUEST);
            if serde_json::from_slice::<Value>(&err_bytes).is_ok() {
                return Response::builder()
                    .status(axum_status)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(err_bytes))
                    .unwrap_or_else(|_| StatusCode::BAD_REQUEST.into_response());
            }
            return openai_error(axum_status, &summary, "invalid_request_error", "upstream_error");
        }

        let final_status = if saw_429 && !saw_non_429 {
            StatusCode::TOO_MANY_REQUESTS
        } else {
            StatusCode::BAD_GATEWAY
        };
        let _ = self.db.insert_request_log(InsertRequestLog {
            requested_model,
            pool_name: route.pool_name,
            upstream_key_name: None,
            provider: None,
            upstream_model: None,
            status: final_status.as_u16() as i64,
            latency_ms: started.elapsed().as_millis() as i64,
            stream: is_stream,
            error_summary: Some(last_error_msg.clone()),
        });

        openai_error(
            final_status,
            &last_error_msg,
            if final_status == StatusCode::TOO_MANY_REQUESTS {
                "rate_limit_error"
            } else {
                "upstream_error"
            },
            "all_attempts_failed",
        )
    }

    pub async fn test_upstream_key(&self, key: &UpstreamKeyRecord) -> KeyTestResult {
        let started = Instant::now();
        let base = match validate_http_url(&key.base_url) {
            Ok(u) => u,
            Err(e) => {
                return KeyTestResult {
                    ok: false,
                    status: None,
                    latency_ms: 0,
                    reply_preview: None,
                    error: Some(e),
                };
            }
        };

        let endpoint = format!("{base}/chat/completions");
        let body = json!({
            "model": key.default_model,
            "messages": [{"role": "user", "content": "Reply with OK"}],
            "max_tokens": 16,
            "stream": false
        });

        let mut req = self
            .client
            .post(&endpoint)
            .header(header::CONTENT_TYPE, "application/json");
        if !key.api_key.trim().is_empty() {
            req = req.bearer_auth(key.api_key.trim());
        }
        for (hk, hv) in key.parsed_extra_headers() {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(hk.as_bytes()),
                HeaderValue::from_str(&hv),
            ) {
                req = req.header(name, val);
            }
        }

        let res = tokio::time::timeout(TEST_KEY_TIMEOUT, req.json(&body).send()).await;
        let latency_ms = started.elapsed().as_millis() as i64;

        match res {
            Ok(Ok(resp)) => {
                let status = resp.status().as_u16();
                let bytes = resp.bytes().await.unwrap_or_default();
                if (200..300).contains(&status) {
                    let preview = serde_json::from_slice::<Value>(&bytes)
                        .ok()
                        .and_then(|v| {
                            v.pointer("/choices/0/message/content")
                                .and_then(|c| c.as_str())
                                .map(|s| truncate_str(s.trim(), 120))
                        });
                    let _ = self.clear_key_cooldowns(&key.id);
                    let _ = self.db.record_upstream_success(&key.id, status as i64);
                    KeyTestResult {
                        ok: true,
                        status: Some(status),
                        latency_ms,
                        reply_preview: preview.or_else(|| Some("OK".into())),
                        error: None,
                    }
                } else {
                    let raw = String::from_utf8_lossy(&bytes);
                    let clean = sanitize_error(&raw, &key.api_key);
                    let _ = self.db.record_upstream_error(
                        &key.id,
                        Some(status as i64),
                        &format!("Test HTTP {status}: {clean}"),
                        None,
                    );
                    KeyTestResult {
                        ok: false,
                        status: Some(status),
                        latency_ms,
                        reply_preview: None,
                        error: Some(if clean.is_empty() {
                            format!("HTTP {status}")
                        } else {
                            clean
                        }),
                    }
                }
            }
            Ok(Err(e)) => {
                let clean = sanitize_error(&e.to_string(), &key.api_key);
                KeyTestResult {
                    ok: false,
                    status: None,
                    latency_ms,
                    reply_preview: None,
                    error: Some(clean),
                }
            }
            Err(_) => KeyTestResult {
                ok: false,
                status: Some(504),
                latency_ms,
                reply_preview: None,
                error: Some("Timeout after 20s waiting for upstream response".into()),
            },
        }
    }
}

pub fn openai_error(status: StatusCode, message: &str, err_type: &str, code: &str) -> Response {
    let body = json!({
        "error": {
            "message": message,
            "type": err_type,
            "code": code
        }
    });
    (status, axum::Json(body)).into_response()
}

fn parse_retry_after(header_val: Option<&str>) -> Option<i64> {
    let raw = header_val?.trim();
    let parsed = raw.parse::<i64>().ok()?;
    Some(parsed.clamp(5, 600))
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn sanitize_error(raw: &str, secret: &str) -> String {
    let mut cleaned = raw.replace(['\r', '\n'], " ");
    let trimmed_secret = secret.trim();
    if !trimmed_secret.is_empty() && trimmed_secret.len() >= 4 {
        cleaned = cleaned.replace(trimmed_secret, "[REDACTED]");
    }
    truncate_str(cleaned.trim(), 240)
}
