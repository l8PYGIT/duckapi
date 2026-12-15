use crate::auth::{extract_client_ip, generate_client_token, is_https_request};
use crate::config::builtin_presets;
use crate::db::{
    now_unix, CreateUpstreamKeyInput, OverviewStats, UpdateUpstreamKeyInput, UpsertPoolInput,
};
use crate::AppState;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::sync::Arc;

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        // Embedded static UI
        .route("/", get(serve_index))
        .route("/assets/app.css", get(serve_css))
        .route("/assets/app.js", get(serve_js))
        // Auth endpoints
        .route("/admin/api/session", get(session_handler))
        .route("/admin/api/login", post(login_handler))
        .route("/admin/api/logout", post(logout_handler))
        // Protected admin API
        .route("/admin/api/overview", get(overview_handler))
        .route("/admin/api/models", get(admin_models_handler))
        .route("/admin/api/keys", get(list_keys_handler).post(create_key_handler))
        .route(
            "/admin/api/keys/{id}",
            put(update_key_handler).delete(delete_key_handler),
        )
        .route("/admin/api/keys/{id}/test", post(test_key_handler))
        .route(
            "/admin/api/keys/{id}/reset-cooldown",
            post(reset_cooldown_handler),
        )
        .route("/admin/api/pools", get(list_pools_handler).post(create_pool_handler))
        .route(
            "/admin/api/pools/{id}",
            put(update_pool_handler).delete(delete_pool_handler),
        )
        .route(
            "/admin/api/client-keys",
            get(list_client_keys_handler).post(create_client_key_handler),
        )
        .route(
            "/admin/api/client-keys/{id}",
            patch(toggle_client_key_handler).delete(delete_client_key_handler),
        )
        .route("/admin/api/playground", post(playground_handler))
}

async fn serve_index() -> impl IntoResponse {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Html(INDEX_HTML),
    )
}

async fn serve_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        APP_CSS,
    )
}

async fn serve_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        APP_JS,
    )
}

fn admin_err(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    if state.auth.is_admin_authenticated(headers) {
        None
    } else {
        Some(admin_err(StatusCode::UNAUTHORIZED, "احراز هویت ادمین لازم است"))
    }
}

async fn session_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    Json(json!({
        "authenticated": state.auth.is_admin_authenticated(&headers)
    }))
    .into_response()
}

#[derive(Deserialize)]
struct LoginRequest {
    password: String,
}

async fn login_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    extensions: Extensions,
    Json(body): Json<LoginRequest>,
) -> Response {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let ip = extract_client_ip(&headers, peer);
    if state.auth.is_login_throttled(&ip) {
        return admin_err(
            StatusCode::TOO_MANY_REQUESTS,
            "تعداد تلاش‌های ناموفق زیاد بود. لطفاً یک دقیقه دیگر دوباره امتحان کنید.",
        );
    }

    if !state.auth.verify_admin_password(&body.password) {
        state.auth.record_login_failure(&ip);
        return admin_err(StatusCode::UNAUTHORIZED, "رمز عبور ادمین اشتباه است.");
    }

    state.auth.clear_login_failures(&ip);
    let cookie = state.auth.build_session_cookie(is_https_request(&headers));
    let mut resp = Json(json!({ "ok": true })).into_response();
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

async fn logout_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let cookie = state.auth.build_logout_cookie(is_https_request(&headers));
    let mut resp = Json(json!({ "ok": true })).into_response();
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

async fn overview_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }

    let keys = match state.db.list_upstream_keys() {
        Ok(v) => v,
        Err(e) => return admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let pools = match state.db.list_pools() {
        Ok(v) => v,
        Err(e) => return admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let client_keys = match state.db.list_client_keys() {
        Ok(v) => v,
        Err(e) => return admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let recent_logs = match state.db.list_recent_logs(50) {
        Ok(v) => v,
        Err(e) => return admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let now = now_unix();
    let mut active_keys = 0usize;
    let mut cooling_keys = 0usize;
    let mut total_success = 0i64;
    let mut total_errors = 0i64;

    for k in &keys {
        total_success += k.success_count;
        total_errors += k.error_count;
        if k.enabled {
            active_keys += 1;
            let model_cds = state.router.active_model_cooldowns_for_key(&k.id, now);
            if k.cooldown_until > now || !model_cds.is_empty() {
                cooling_keys += 1;
            }
        }
    }

    let ok_latencies: Vec<i64> = recent_logs
        .iter()
        .filter(|l| (200..300).contains(&l.status))
        .map(|l| l.latency_ms)
        .collect();
    let recent_avg_latency_ms = if ok_latencies.is_empty() {
        0
    } else {
        ok_latencies.iter().sum::<i64>() / ok_latencies.len() as i64
    };

    let stats = OverviewStats {
        total_keys: keys.len(),
        active_keys,
        cooling_keys,
        total_pools: pools.len(),
        total_client_keys: client_keys.len(),
        total_success,
        total_errors,
        recent_avg_latency_ms,
    };

    Json(json!({
        "stats": stats,
        "recent_logs": recent_logs,
        "presets": builtin_presets(),
    }))
    .into_response()
}

async fn admin_models_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.router.list_openai_models() {
        Ok(v) => Json(v).into_response(),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_keys_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    let now = now_unix();
    match state.db.list_upstream_keys() {
        Ok(records) => {
            let public: Vec<_> = records
                .into_iter()
                .map(|r| {
                    let mcds = state.router.active_model_cooldowns_for_key(&r.id, now);
                    r.to_public(now, mcds)
                })
                .collect();
            Json(json!({ "keys": public, "presets": builtin_presets() })).into_response()
        }
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn create_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<CreateUpstreamKeyInput>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.create_upstream_key(input) {
        Ok(rec) => {
            let now = now_unix();
            (
                StatusCode::CREATED,
                Json(json!({ "key": rec.to_public(now, vec![]) })),
            )
                .into_response()
        }
        Err(e) => admin_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn update_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpdateUpstreamKeyInput>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.update_upstream_key(&id, input) {
        Ok(Some(rec)) => {
            let now = now_unix();
            let mcds = state.router.active_model_cooldowns_for_key(&rec.id, now);
            Json(json!({ "key": rec.to_public(now, mcds) })).into_response()
        }
        Ok(None) => admin_err(StatusCode::NOT_FOUND, "کلید مورد نظر پیدا نشد"),
        Err(e) => admin_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    let _ = state.router.clear_key_cooldowns(&id);
    match state.db.delete_upstream_key(&id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => admin_err(StatusCode::NOT_FOUND, "کلید مورد نظر پیدا نشد"),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn test_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    let key = match state.db.get_upstream_key(&id) {
        Ok(Some(k)) => k,
        Ok(None) => return admin_err(StatusCode::NOT_FOUND, "کلید مورد نظر پیدا نشد"),
        Err(e) => return admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let result = state.router.test_upstream_key(&key).await;
    Json(result).into_response()
}

async fn reset_cooldown_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.router.clear_key_cooldowns(&id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => admin_err(StatusCode::NOT_FOUND, "کلید مورد نظر پیدا نشد"),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_pools_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.list_pools() {
        Ok(pools) => Json(json!({ "pools": pools })).into_response(),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn create_pool_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(input): Json<UpsertPoolInput>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.create_pool(input) {
        Ok(pool) => (StatusCode::CREATED, Json(json!({ "pool": pool }))).into_response(),
        Err(e) => admin_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn update_pool_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<UpsertPoolInput>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.update_pool(&id, input) {
        Ok(Some(pool)) => Json(json!({ "pool": pool })).into_response(),
        Ok(None) => admin_err(StatusCode::NOT_FOUND, "استخر مورد نظر پیدا نشد"),
        Err(e) => admin_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_pool_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.delete_pool(&id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => admin_err(StatusCode::NOT_FOUND, "استخر مورد نظر پیدا نشد"),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_client_keys_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.list_client_keys() {
        Ok(keys) => Json(json!({ "client_keys": keys })).into_response(),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct CreateClientKeyBody {
    name: String,
}

async fn create_client_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<CreateClientKeyBody>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    let (raw_key, prefix, hash) = generate_client_token();
    match state.db.create_client_key(&body.name, &prefix, &hash) {
        Ok(key) => (
            StatusCode::CREATED,
            Json(json!({ "client_key": key, "raw_key": raw_key })),
        )
            .into_response(),
        Err(e) => admin_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct ToggleClientKeyBody {
    enabled: bool,
}

async fn toggle_client_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<ToggleClientKeyBody>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.toggle_client_key(&id, body.enabled) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => admin_err(StatusCode::NOT_FOUND, "کلید کلاینت پیدا نشد"),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn delete_client_key_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    match state.db.delete_client_key(&id) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => admin_err(StatusCode::NOT_FOUND, "کلید کلاینت پیدا نشد"),
        Err(e) => admin_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn playground_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(resp) = require_admin(&state, &headers) {
        return resp;
    }
    let map: Map<String, Value> = match body {
        Value::Object(m) => m,
        _ => return admin_err(StatusCode::BAD_REQUEST, "بدنه درخواست باید JSON Object باشد"),
    };
    state.router.chat_completions(map).await
}
