use axum::body::Body;
use axum::extract::State;
use axum::http::{header, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use duckapi::auth::generate_client_token;
use duckapi::db::{CreateUpstreamKeyInput, Db, PoolMemberInput, UpsertPoolInput};
use duckapi::{build_router, AppState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower::ServiceExt;

#[derive(Clone)]
struct MockBehavior {
    name: String,
    mode: Arc<Mutex<String>>,
    hits: Arc<AtomicUsize>,
    seen_models: Arc<Mutex<Vec<String>>>,
}

async fn spawn_mock_upstream(name: &str, initial_mode: &str) -> (String, MockBehavior) {
    let behavior = MockBehavior {
        name: name.to_string(),
        mode: Arc::new(Mutex::new(initial_mode.to_string())),
        hits: Arc::new(AtomicUsize::new(0)),
        seen_models: Arc::new(Mutex::new(Vec::new())),
    };

    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|State(b): State<MockBehavior>, Json(payload): Json<Value>| async move {
                b.hits.fetch_add(1, Ordering::SeqCst);
                let model = payload
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let is_stream = payload
                    .get("stream")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                b.seen_models.lock().unwrap().push(model.clone());

                let mode = b.mode.lock().unwrap().clone();
                match mode.as_str() {
                    "ok" => {
                        if is_stream {
                            let sse = format!(
                                "data: {{\"id\":\"cmpl-1\",\"choices\":[{{\"delta\":{{\"content\":\"from-{}-{}\"}}}}]}}\n\ndata: [DONE]\n\n",
                                b.name, model
                            );
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(header::CONTENT_TYPE, "text/event-stream")
                                .body(Body::from(sse))
                                .unwrap()
                        } else {
                            Json(json!({
                                "id": "chatcmpl-test",
                                "object": "chat.completion",
                                "model": model,
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": format!("reply-from-{}:{}", b.name, model)
                                    },
                                    "finish_reason": "stop"
                                }]
                            }))
                            .into_response()
                        }
                    }
                    "429" => Response::builder()
                        .status(StatusCode::TOO_MANY_REQUESTS)
                        .header(header::RETRY_AFTER, "12")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(r#"{"error":{"message":"rate limited"}}"#))
                        .unwrap(),
                    "429_only_flash" => {
                        if model == "gemini-2.5-flash" {
                            Response::builder()
                                .status(StatusCode::TOO_MANY_REQUESTS)
                                .header(header::RETRY_AFTER, "30")
                                .header(header::CONTENT_TYPE, "application/json")
                                .body(Body::from(r#"{"error":{"message":"flash limited"}}"#))
                                .unwrap()
                        } else {
                            Json(json!({
                                "id": "chatcmpl-fallback",
                                "choices": [{"message": {"role": "assistant", "content": format!("ok-{}", model)}}]
                            }))
                            .into_response()
                        }
                    }
                    "401" => (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"message": "bad upstream key"}})),
                    )
                        .into_response(),
                    "404" => (
                        StatusCode::NOT_FOUND,
                        Json(json!({"error": {"message": "model not found upstream"}})),
                    )
                        .into_response(),
                    _ => (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response(),
                }
            }),
        )
        .with_state(behavior.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    (format!("http://{addr}/v1"), behavior)
}

async fn read_json(resp: Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn cross_provider_auto_pool_failover_and_sse_streaming() {
    let (url_a, mock_a) = spawn_mock_upstream("groqA", "429").await;
    let (url_b, mock_b) = spawn_mock_upstream("geminiB", "ok").await;

    let db = Db::open_in_memory().unwrap();
    db.create_upstream_key(CreateUpstreamKeyInput {
        name: "a-groq-1".into(),
        provider: "groq".into(),
        base_url: url_a,
        api_key: "demo_token_a".into(),
        default_model: "llama-3.3-70b-versatile".into(),
        extra_headers: BTreeMap::new(),
        enabled: true,
    })
    .unwrap();
    db.create_upstream_key(CreateUpstreamKeyInput {
        name: "b-gemini-1".into(),
        provider: "gemini".into(),
        base_url: url_b,
        api_key: "demo_token_b".into(),
        default_model: "gemini-2.5-flash".into(),
        extra_headers: BTreeMap::new(),
        enabled: true,
    })
    .unwrap();

    let state = AppState::new(db, "admin-pass".into(), Some("gw-test-token".into())).unwrap();
    let app = build_router(state.clone());

    // 1. Missing auth -> 401
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"auto","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Non-streaming auto pool -> groq-1 hits 429, seamlessly fails over to gemini-1
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer gw-test-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"model":"auto","messages":[{"role":"user","content":"hi"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("x-gateway-provider").unwrap(), "gemini");
    assert_eq!(resp.headers().get("x-gateway-key").unwrap(), "b-gemini-1");
    let body = read_json(resp).await;
    assert_eq!(
        body["choices"][0]["message"]["content"],
        "reply-from-geminiB:gemini-2.5-flash"
    );
    assert_eq!(mock_a.hits.load(Ordering::SeqCst), 1);
    assert_eq!(mock_b.hits.load(Ordering::SeqCst), 1);

    // 3. SSE streaming also succeeds and sets X-Accel-Buffering: no (groq-1 skipped due to cooldown)
    let stream_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer gw-test-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"model":"auto","stream":true,"messages":[{"role":"user","content":"hi"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), StatusCode::OK);
    assert_eq!(stream_resp.headers().get("x-accel-buffering").unwrap(), "no");
    let sse_bytes = stream_resp.into_body().collect().await.unwrap().to_bytes();
    let sse_text = String::from_utf8_lossy(&sse_bytes);
    assert!(sse_text.contains("from-geminiB-gemini-2.5-flash"));
    assert!(sse_text.contains("data: [DONE]"));
    // groq-1 was cooling down so it wasn't hammered again
    assert_eq!(mock_a.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn same_key_multi_model_fallback_and_openrouter_slug_and_404_safety() {
    let (url_gem, _mock_gem) = spawn_mock_upstream("gem", "429_only_flash").await;
    let (url_or, mock_or) = spawn_mock_upstream("or", "ok").await;
    let (url_404, _mock_404) = spawn_mock_upstream("bad404", "404").await;

    let db = Db::open_in_memory().unwrap();
    let gem_key = db
        .create_upstream_key(CreateUpstreamKeyInput {
            name: "gemini-multi".into(),
            provider: "gemini".into(),
            base_url: url_gem,
            api_key: "demo_multi_token".into(),
            default_model: "gemini-2.5-flash".into(),
            extra_headers: BTreeMap::new(),
            enabled: true,
        })
        .unwrap();
    let _or_key = db
        .create_upstream_key(CreateUpstreamKeyInput {
            name: "or-1".into(),
            provider: "openrouter".into(),
            base_url: url_or,
            api_key: "demo_or_token".into(),
            default_model: "openrouter/free".into(),
            extra_headers: BTreeMap::new(),
            enabled: true,
        })
        .unwrap();
    let custom_key = db
        .create_upstream_key(CreateUpstreamKeyInput {
            name: "local-ollama".into(),
            provider: "custom".into(),
            base_url: url_404,
            api_key: "".into(),
            default_model: "llama3".into(),
            extra_headers: BTreeMap::new(),
            enabled: true,
        })
        .unwrap();

    // Pool with SAME key twice (flash -> flash-lite)
    db.create_pool(UpsertPoolInput {
        name: "gem-fallback".into(),
        strategy: "priority".into(),
        enabled: true,
        members: vec![
            PoolMemberInput {
                upstream_key_id: gem_key.id.clone(),
                model_override: Some("gemini-2.5-flash".into()),
                priority: 10,
                enabled: true,
            },
            PoolMemberInput {
                upstream_key_id: gem_key.id.clone(),
                model_override: Some("gemini-2.5-flash-lite".into()),
                priority: 20,
                enabled: true,
            },
        ],
    })
    .unwrap();

    let (raw_client_key, prefix, hash) = generate_client_token();
    db.create_client_key("bot", &prefix, &hash).unwrap();

    let state = AppState::new(db.clone(), "admin-pass".into(), None).unwrap();
    let app = build_router(state);

    // 1. Same-key multi-model fallback: flash gets 429 -> flash-lite on SAME key succeeds!
    let r1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"gem-fallback","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let b1 = read_json(r1).await;
    assert_eq!(b1["choices"][0]["message"]["content"], "ok-gemini-2.5-flash-lite");

    // 2. Requesting "openrouter/free" preserves the exact slug "openrouter/free" (does NOT strip "openrouter/")
    let r2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"openrouter/free","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    assert_eq!(
        mock_or.seen_models.lock().unwrap().last().unwrap(),
        "openrouter/free"
    );

    // 3. Provider-prefixed "openrouter:meta-llama/llama-3.3-70b-instruct:free" sends full slug verbatim
    let r3 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"model":"openrouter:meta-llama/llama-3.3-70b-instruct:free","messages":[]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    assert_eq!(
        mock_or.seen_models.lock().unwrap().last().unwrap(),
        "meta-llama/llama-3.3-70b-instruct:free"
    );

    // 4. "custom:llama3" must NOT pool across custom endpoints -> 404
    let r4 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"custom:llama3","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::NOT_FOUND);

    // 5. Direct key 404 does NOT poison key cooldown!
    let r5 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"key:local-ollama/bad-model","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r5.status(), StatusCode::NOT_FOUND);
    let refreshed_custom = db.get_upstream_key(&custom_key.id).unwrap().unwrap();
    assert_eq!(refreshed_custom.cooldown_until, 0);

    // 6. GET /v1/models lists pools, key:<name>, and non-custom <provider>:<default_model>
    let r6 = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/models")
                .header("authorization", format!("Bearer {raw_client_key}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r6.status(), StatusCode::OK);
    let models = read_json(r6).await;
    let ids: Vec<&str> = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"auto"));
    assert!(ids.contains(&"gem-fallback"));
    assert!(ids.contains(&"key:local-ollama"));
    assert!(ids.contains(&"openrouter:openrouter/free"));
    assert!(!ids.iter().any(|id| id.starts_with("custom:")));
}

#[tokio::test]
async fn key_wide_401_skips_same_key_in_remaining_pool_members() {
    let (url_401, mock_401) = spawn_mock_upstream("badauth", "401").await;
    let (url_ok, mock_ok) = spawn_mock_upstream("good", "ok").await;

    let db = Db::open_in_memory().unwrap();
    let bad_key = db
        .create_upstream_key(CreateUpstreamKeyInput {
            name: "bad-groq".into(),
            provider: "groq".into(),
            base_url: url_401,
            api_key: "demo_bad_token".into(),
            default_model: "m1".into(),
            extra_headers: BTreeMap::new(),
            enabled: true,
        })
        .unwrap();
    let good_key = db
        .create_upstream_key(CreateUpstreamKeyInput {
            name: "good-groq".into(),
            provider: "groq".into(),
            base_url: url_ok,
            api_key: "demo_good_token".into(),
            default_model: "m3".into(),
            extra_headers: BTreeMap::new(),
            enabled: true,
        })
        .unwrap();

    db.create_pool(UpsertPoolInput {
        name: "mixed".into(),
        strategy: "priority".into(),
        enabled: true,
        members: vec![
            PoolMemberInput {
                upstream_key_id: bad_key.id.clone(),
                model_override: Some("m1".into()),
                priority: 10,
                enabled: true,
            },
            PoolMemberInput {
                upstream_key_id: bad_key.id.clone(),
                model_override: Some("m2".into()),
                priority: 20,
                enabled: true,
            },
            PoolMemberInput {
                upstream_key_id: good_key.id.clone(),
                model_override: Some("m3".into()),
                priority: 30,
                enabled: true,
            },
        ],
    })
    .unwrap();

    let state = AppState::new(db, "admin".into(), Some("tok".into())).unwrap();
    let app = build_router(state);

    let r = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("authorization", "Bearer tok")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"model":"mixed","messages":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    // bad_key was only hit ONCE (second member m2 skipped because 401 set key-wide cooldown)
    assert_eq!(mock_401.hits.load(Ordering::SeqCst), 1);
    assert_eq!(mock_ok.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn admin_auth_key_masking_pool_crud_and_playground() {
    let (url_ok, _mock_ok) = spawn_mock_upstream("panel-mock", "ok").await;
    let db = Db::open_in_memory().unwrap();
    let state = AppState::new(db, "panel-secret-99".into(), None).unwrap();
    let app = build_router(state);

    // 1. Healthcheck & embedded HTML work without auth
    let health = app
        .clone()
        .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    let index = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(index.status(), StatusCode::OK);

    // 2. Unauthenticated admin endpoint -> 401
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/api/keys")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 3. Login -> gets HttpOnly session cookie
    let login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/admin/api/login")
                .header("content-type", "application/json")
                .header("x-real-ip", "203.0.113.42")
                .body(Body::from(r#"{"password":"panel-secret-99"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let set_cookie = login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains("HttpOnly"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    // 4. Create upstream key via admin API -> verify raw secret is NEVER returned in GET /admin/api/keys
    let secret_raw = "demo_panel_token_abcd";
    let create_key = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/admin/api/keys")
                .header(header::COOKIE, &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "groq-panel",
                        "provider": "groq",
                        "base_url": url_ok,
                        "api_key": secret_raw,
                        "default_model": "llama-3.3-70b-versatile",
                        "enabled": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_key.status(), StatusCode::CREATED);
    let created_json = read_json(create_key).await;
    let key_id = created_json["key"]["id"].as_str().unwrap().to_string();
    assert!(!created_json.to_string().contains(secret_raw));
    assert_eq!(created_json["key"]["api_key_masked"], "demo••••abcd");

    let list_keys = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/admin/api/keys")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_keys.status(), StatusCode::OK);
    let list_json = read_json(list_keys).await;
    assert!(!list_json.to_string().contains(secret_raw));

    // 5. Live Test endpoint works
    let test_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/admin/api/keys/{key_id}/test"))
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_res.status(), StatusCode::OK);
    let test_json = read_json(test_res).await;
    assert_eq!(test_json["ok"], true);

    // 6. Playground routes through auto pool successfully
    let pg = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/admin/api/playground")
                .header(header::COOKIE, &cookie_pair)
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"model":"auto","stream":false,"messages":[{"role":"user","content":"hello"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pg.status(), StatusCode::OK);
    assert_eq!(pg.headers().get("x-gateway-key").unwrap(), "groq-panel");
}
