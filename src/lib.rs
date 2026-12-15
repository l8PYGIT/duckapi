pub mod admin;
pub mod auth;
pub mod config;
pub mod db;
pub mod openai;
pub mod router;

use crate::auth::AuthManager;
use crate::db::Db;
use crate::router::GatewayRouter;
use axum::http::Method;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

pub struct AppState {
    pub db: Db,
    pub auth: AuthManager,
    pub router: GatewayRouter,
}

impl AppState {
    pub fn new(db: Db, admin_password: String, gateway_api_key: Option<String>) -> Result<Arc<Self>, String> {
        let auth = AuthManager::new(admin_password, gateway_api_key);
        let router = GatewayRouter::new(db.clone())?;
        Ok(Arc::new(Self { db, auth, router }))
    }
}

async fn health_handler() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers(Any);

    Router::new()
        .route("/health", get(health_handler))
        .merge(openai::routes())
        .merge(admin::routes())
        .layer(RequestBodyLimitLayer::new(10 * 1024 * 1024))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
