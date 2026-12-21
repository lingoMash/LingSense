//! 通信加密中间件：SM2 包裹 SM4 会话密钥、按 `X-Encrypted` 头加解密 JSON 正文。

use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use lingsense_api::crypto::{
    self, ALGORITHM, CryptoContext, ENCRYPTED_HEADER, ENCRYPTED_KEY_HEADER, LayerState,
};
use lingsense_api::envelope;
use lingsense_api::error::ApiError;
use lingsense_api::locale::RequestLocale;
use lingsense_api::request_id::{self, RequestId};
use lingsense_core::error::ErrorCode;
use lingsense_core::id::IdGenerator;
use serde_json::{Value, json};
use tower::ServiceExt;

/// 与单元测试共用的 SM2 私钥 / 公钥 / 包裹后的 SM4 密钥密文。
const TEST_PRIVATE_KEY: &str = "3ddd2a3679bf6f1dfc3b49d3e99114718e48ec170eb4e4d3a82052dab19e8b50";
const TEST_PUBLIC_KEY: &str = "0412d4950f2e684e4747229d334ab4a029a94caa7506b22e2bb472cc4b65ead116c92353dda604544b2aa0a8a90202493eead66ed0dcc1e025380dfece3b6403d1";
const TEST_SM4_KEY_HEX: &str = "0123456789abcdeffedcba9876543210";
const TEST_SM2_CIPHERTEXT: &str = "04a085bd036b1e2decd5bfa5343936b96b85104d1ec28f87fe5252137d059a4cf1e7967b5adf27808770696fc5956bee9200472b43979d27a413d266a883308acfa6da5f9db263a4727cdf08ba683ab031ec42d980a2b51cd507caef122cfb4ebb127df81e45aaed74820589ceb1aee458d7bc94b6cd18b3a102422738b896e1f7";

fn context() -> CryptoContext {
    CryptoContext::from_private_hex(TEST_PRIVATE_KEY).expect("valid key")
}

fn sm4_key() -> [u8; 16] {
    let mut key = [0u8; 16];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&TEST_SM4_KEY_HEX[index * 2..index * 2 + 2], 16).unwrap();
    }
    key
}

/// 与真实路由同构：业务路由 → 成功信封 → 通信加密 → 请求标识。
fn app(crypto: Option<CryptoContext>) -> Router {
    async fn echo(Json(payload): Json<Value>) -> Json<Value> {
        Json(json!({ "received": payload }))
    }

    async fn ping() -> Json<Value> {
        Json(json!({ "pong": true }))
    }

    async fn missing(
        Extension(request_id): Extension<RequestId>,
        RequestLocale(locale): RequestLocale,
    ) -> ApiError {
        ApiError::new(&request_id, ErrorCode::NotFound, locale)
    }

    async fn plain() -> impl IntoResponse {
        (
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "plain body",
        )
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let layer_state = LayerState {
        context: crypto,
        scripts: None,
    };
    Router::new()
        .route("/api/v1/echo", post(echo))
        .route("/api/v1/ping", get(ping))
        .route("/api/v1/missing", get(missing))
        .route("/api/v1/plain", get(plain))
        .route("/healthz", get(ping))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(layer_state, crypto::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

/// 临时脚本根目录，测试结束时清理。
struct TempScriptRoot(PathBuf);

impl Drop for TempScriptRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 构造含开关开 / 关两个脚本的运行时。
fn scripts_host() -> (TempScriptRoot, Arc<lingsense_rhai::ScriptHost>) {
    let root = std::env::temp_dir().join(format!(
        "lingsense-crypto-scripts-{}",
        IdGenerator::new(0).expect("valid node id").next_id()
    ));
    std::fs::create_dir_all(&root).expect("create script root");
    for (id, require_encryption) in [("crypto_on", true), ("crypto_off", false)] {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).expect("create script dir");
        std::fs::write(
            dir.join("manifest.toml"),
            format!(
                "kind = \"script\"\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\nentries = [\"invoke\"]\nexposure = [\"api\", \"frontend\"]\nrequire_encryption = {require_encryption}\n"
            ),
        )
        .expect("write manifest");
        std::fs::write(dir.join("main.rhai"), "fn invoke(ctx, args) { \"ok\" }")
            .expect("write script");
    }
    let config = lingsense_rhai::ScriptRuntimeConfig::new(
        root.clone(),
        IdGenerator::new(0).expect("valid node id").next_id(),
        IdGenerator::new(0).expect("valid node id"),
        lingsense_rhai::ScriptLimits::default(),
    );
    let runtime = lingsense_rhai::ScriptRuntime::load(config.clone()).expect("load scripts");
    (
        TempScriptRoot(root),
        Arc::new(lingsense_rhai::ScriptHost::new(config, runtime)),
    )
}

async fn send(app: &Router, request: Request<Body>) -> axum::response::Response {
    app.clone().oneshot(request).await.unwrap()
}

async fn body_bytes(response: axum::response::Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

fn encrypted_request_body(plaintext: &str) -> String {
    context()
        .encrypt(&sm4_key(), plaintext.as_bytes())
        .expect("encrypt")
}

fn decrypt_response_body(raw: &[u8]) -> Value {
    let text = std::str::from_utf8(raw).expect("utf8 ciphertext");
    let plaintext = context()
        .decrypt(&sm4_key(), text)
        .expect("decrypt response");
    serde_json::from_slice(&plaintext).expect("json response")
}

#[tokio::test]
async fn public_key_endpoint_reports_state() {
    let ids = IdGenerator::new(0).expect("valid node id");
    let router = Router::new()
        .route("/api/v1/crypto/public-key", get(crypto::public_key))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
        .with_state(Some(context()));
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/v1/crypto/public-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["data"]["enabled"], true);
    assert_eq!(json["data"]["algorithm"], ALGORITHM);
    assert_eq!(json["data"]["publicKey"], TEST_PUBLIC_KEY);

    let ids = IdGenerator::new(0).expect("valid node id");
    let router = Router::new()
        .route("/api/v1/crypto/public-key", get(crypto::public_key))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
        .with_state(Option::<CryptoContext>::None);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/v1/crypto/public-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["data"]["enabled"], false);
    assert!(json["data"].get("publicKey").is_none());
}

#[tokio::test]
async fn leaves_plain_requests_and_responses_untouched() {
    let response = send(
        &app(Some(context())),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"alice"}"#))
            .unwrap(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["data"]["received"]["name"], "alice");
}

#[tokio::test]
async fn decrypts_request_and_encrypts_response() {
    let encrypted_body = encrypted_request_body(r#"{"name":"alice","password":"p@ss"}"#);

    let response = send(
        &app(Some(context())),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(encrypted_body))
            .unwrap(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; charset=utf-8"
    );
    let request_id = response
        .headers()
        .get(request_id::REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();

    let raw = body_bytes(response).await;
    let raw_text = std::str::from_utf8(&raw).unwrap();
    assert!(!raw_text.contains("alice"), "响应正文应为密文：{raw_text}");
    let json = decrypt_response_body(&raw);
    assert_eq!(json["code"], 200);
    assert_eq!(json["requestId"], request_id);
    assert_eq!(json["data"]["received"]["name"], "alice");
    assert_eq!(json["data"]["received"]["password"], "p@ss");
}

#[tokio::test]
async fn encrypts_json_response_for_empty_body_request() {
    let response = send(
        &app(Some(context())),
        Request::builder()
            .uri("/api/v1/ping")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    let json = decrypt_response_body(&body_bytes(response).await);
    assert_eq!(json["data"]["pong"], true);
}

#[tokio::test]
async fn rejects_missing_or_invalid_encrypted_key() {
    let cases = [
        (None, "missing_encrypted_key"),
        (Some("not-hex"), "invalid_encrypted_key"),
        (Some("0400000000"), "invalid_encrypted_key"),
    ];
    for (key_header, expected_reason) in cases {
        let mut builder = Request::builder()
            .uri("/api/v1/ping")
            .header(ENCRYPTED_HEADER, ALGORITHM);
        if let Some(value) = key_header {
            builder = builder.header(ENCRYPTED_KEY_HEADER, value);
        }
        let response = send(&app(Some(context())), builder.body(Body::empty()).unwrap()).await;

        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "用例：{key_header:?}"
        );
        assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
        let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
        assert_eq!(json["error_code"], "invalid_arguments");
        assert_eq!(json["details"]["reason"], expected_reason);
    }
}

#[tokio::test]
async fn rejects_invalid_ciphertext_with_plain_error_envelope() {
    let cases = [
        "not-base64!!!".to_owned(),
        // 长度不足 IV + 一个分组。
        STANDARD.encode([0u8; 20]),
        // 密文长度不是分组大小的整数倍。
        STANDARD.encode([0u8; 47]),
    ];

    for payload in cases {
        let response = send(
            &app(Some(context())),
            Request::builder()
                .method("POST")
                .uri("/api/v1/echo")
                .header(header::CONTENT_TYPE, "application/json")
                .header(ENCRYPTED_HEADER, ALGORITHM)
                .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await;

        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "用例：{payload}"
        );
        assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
        let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
        assert_eq!(json["error_code"], "invalid_arguments");
        assert_eq!(json["details"]["reason"], "invalid_ciphertext");
    }

    // 篡改合法密文中的一个字节：SM3 摘要校验失败，按 invalid_ciphertext 拒绝。
    let valid = encrypted_request_body(r#"{"name":"alice"}"#);
    let mut payload = STANDARD.decode(&valid).expect("base64");
    let cipher_index = payload.len() - 33;
    payload[cipher_index] ^= 0x01;
    let response = send(
        &app(Some(context())),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(STANDARD.encode(payload)))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["error_code"], "invalid_arguments");
    assert_eq!(json["details"]["reason"], "invalid_ciphertext");
}

#[tokio::test]
async fn encrypts_error_envelopes_for_encrypted_requests() {
    let response = send(
        &app(Some(context())),
        Request::builder()
            .uri("/api/v1/missing")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    let json = decrypt_response_body(&body_bytes(response).await);
    assert_eq!(json["code"], 404);
    assert_eq!(json["error_code"], "not_found");
}

#[tokio::test]
async fn leaves_non_json_and_non_api_responses_untouched() {
    let app = app(Some(context()));

    let response = send(
        &app,
        Request::builder()
            .uri("/api/v1/plain")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    assert_eq!(body_bytes(response).await, b"plain body");

    let response = send(
        &app,
        Request::builder()
            .uri("/healthz")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["pong"], true);
}

#[tokio::test]
async fn rejects_plaintext_requests_for_required_paths() {
    let required = || {
        context().with_required_paths(vec!["/api/v1/echo".to_owned(), "/api/v1/ping".to_owned()])
    };

    // 命中 required_paths 的明文 POST：400 encryption_required，明文错误信封。
    let response = send(
        &app(Some(required())),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"alice"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["error_code"], "invalid_arguments");
    assert_eq!(json["details"]["reason"], "encryption_required");

    // 未知算法标识按明文处理，同样拒绝。
    let response = send(
        &app(Some(required())),
        Request::builder()
            .uri("/api/v1/ping")
            .header(ENCRYPTED_HEADER, "sm2+sm4")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["details"]["reason"], "encryption_required");

    // 带合法加密头的请求照常通过，并返回加密响应。
    let encrypted_body = encrypted_request_body(r#"{"name":"alice"}"#);
    let response = send(
        &app(Some(required())),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(encrypted_body))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    let json = decrypt_response_body(&body_bytes(response).await);
    assert_eq!(json["data"]["received"]["name"], "alice");

    // 无正文的 GET 同样需要加密头。
    let response = send(
        &app(Some(required())),
        Request::builder()
            .uri("/api/v1/ping")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);

    // 未命中 required_paths 的接口仍允许明文。
    let response = send(
        &app(Some(required())),
        Request::builder()
            .uri("/api/v1/missing")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["error_code"], "not_found");
}

#[tokio::test]
async fn script_business_encryption_switch_controls_enforcement() {
    async fn invoke() -> Json<Value> {
        Json(json!({ "ok": true }))
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let (_root, host) = scripts_host();
    let layer_state = LayerState {
        context: Some(context()),
        scripts: Some(host),
    };
    let router = Router::new()
        .route("/api/v1/scripts/crypto_on/invoke", post(invoke))
        .route("/api/v1/scripts/crypto_off/invoke", post(invoke))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(layer_state, crypto::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    // require_encryption = true：明文请求被拒绝。
    let response = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/api/v1/scripts/crypto_on/invoke")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["details"]["reason"], "encryption_required");

    // require_encryption = true：加密请求正常并返回加密响应。
    let encrypted_body = encrypted_request_body("{}");
    let response = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/api/v1/scripts/crypto_on/invoke")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(encrypted_body.clone()))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    assert_eq!(
        decrypt_response_body(&body_bytes(response).await)["data"]["ok"],
        true
    );

    // require_encryption = false：明文请求放行，响应为明文。
    let response = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/api/v1/scripts/crypto_off/invoke")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["data"]["ok"], true);

    // require_encryption = false 时主动加密仍受支持。
    let response = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/api/v1/scripts/crypto_off/invoke")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(encrypted_body))
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers().get(ENCRYPTED_HEADER).unwrap(), ALGORITHM);
    assert_eq!(
        decrypt_response_body(&body_bytes(response).await)["data"]["ok"],
        true
    );
}

#[tokio::test]
async fn realtime_upgrade_path_skips_required_encryption() {
    async fn upgrading() -> impl IntoResponse {
        (StatusCode::SWITCHING_PROTOCOLS, "ws-upgrade")
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let layer_state = LayerState {
        context: Some(
            context().with_required_paths(vec!["/api/v1/ws".to_owned(), "/api/v1/*".to_owned()]),
        ),
        scripts: None,
    };
    let router = Router::new()
        .route("/api/v1/ws", get(upgrading))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(layer_state, crypto::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    // 即使强制加密路径覆盖了 /api/v1/ws（乃至整个 /api/v1/*），升级请求仍按明文放行。
    let response = send(
        &router,
        Request::builder()
            .uri("/api/v1/ws?ticket=abc")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    assert_eq!(body_bytes(response).await, b"ws-upgrade");

    // 其余 /api/v1 路径仍按配置强制加密。
    let response = send(
        &router,
        Request::builder()
            .uri("/api/v1/other")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["details"]["reason"], "encryption_required");
}

#[tokio::test]
async fn rejects_encrypted_request_when_key_is_not_configured() {
    let encrypted_body = encrypted_request_body(r#"{"name":"alice"}"#);
    let response = send(
        &app(None),
        Request::builder()
            .method("POST")
            .uri("/api/v1/echo")
            .header(header::CONTENT_TYPE, "application/json")
            .header(ENCRYPTED_HEADER, ALGORITHM)
            .header(ENCRYPTED_KEY_HEADER, TEST_SM2_CIPHERTEXT)
            .body(Body::from(encrypted_body))
            .unwrap(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response.headers().get(ENCRYPTED_HEADER).is_none());
    let json: Value = serde_json::from_slice(&body_bytes(response).await).unwrap();
    assert_eq!(json["error_code"], "internal");
}
