use crate::router::openai_error;
use crate::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/v1/chat/completions", post(chat_completions_handler))
        .route("/v1/models", get(list_models_handler))
}

fn check_gateway_auth(headers: &HeaderMap, state: &AppState) -> Option<Response> {
    match state.auth.verify_gateway_request(headers, &state.db) {
        Ok(true) => None,
        Ok(false) => Some(openai_error(
            StatusCode::UNAUTHORIZED,
            "Invalid or missing Bearer API key",
            "authentication_error",
            "invalid_api_key",
        )),
        Err(e) => Some(openai_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &e,
            "server_error",
            "auth_check_failed",
        )),
    }
}

async fn list_models_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if let Some(err_resp) = check_gateway_auth(&headers, &state) {
        return err_resp;
    }
    match state.router.list_openai_models() {
        Ok(val) => Json(val).into_response(),
        Err(e) => openai_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &e,
            "server_error",
            "models_list_failed",
        ),
    }
}

async fn chat_completions_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    payload: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if let Some(err_resp) = check_gateway_auth(&headers, &state) {
        return err_resp;
    }

    let body_value = match payload {
        Ok(Json(v)) => v,
        Err(e) => {
            return openai_error(
                StatusCode::BAD_REQUEST,
                &format!("Invalid JSON payload: {e}"),
                "invalid_request_error",
                "invalid_json",
            );
        }
    };

    let map: Map<String, Value> = match body_value {
        Value::Object(m) => m,
        _ => {
            return openai_error(
                StatusCode::BAD_REQUEST,
                "Request body must be a JSON object",
                "invalid_request_error",
                "invalid_body",
            );
        }
    };

    state.router.chat_completions(map).await
}
