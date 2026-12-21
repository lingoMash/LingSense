//! 前端提交日志中间件：debug 级别下合并记录请求参数与接口返回，且不改变正文透传。

use std::io;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use futures::stream;
use http_body_util::BodyExt;
use lingsense_api::envelope;
use lingsense_api::request_id;
use lingsense_api::request_log;
use lingsense_core::id::IdGenerator;
use serde_json::{Value, json};
use tower::ServiceExt;

const LOG_MESSAGE: &str = "frontend request logged";

/// 共享写入缓冲：捕获 tracing 输出供断言。
#[derive(Clone, Default)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl SharedBuffer {
    /// 按行解析为 JSON 日志记录。
    fn records(&self) -> Vec<Value> {
        let output = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        output
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// 过滤出前端提交日志记录。
    fn submission_records(&self) -> Vec<Value> {
        self.records()
            .into_iter()
            .filter(|record| record["fields"]["message"] == LOG_MESSAGE)
            .collect()
    }
}

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for BufferWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SharedBuffer {
    type Writer = BufferWriter;

    fn make_writer(&'a self) -> Self::Writer {
        BufferWriter(self.0.clone())
    }
}

/// 与真实路由同构：业务路由 → 成功信封 → 前端提交日志 → 请求标识。
fn app() -> Router {
    async fn submit(Json(payload): Json<Value>) -> Json<Value> {
        Json(json!({
            "echo": payload,
            "accessToken": "issued-token",
        }))
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    Router::new()
        .route("/api/v1/demo", post(submit))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

#[tokio::test]
async fn logs_params_and_response_in_one_debug_record() {
    let buffer = SharedBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let response = app()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/demo?page=2")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"username":"alice","password":"p@ss"}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let request_id = response
        .headers()
        .get(request_id::REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let envelope: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(envelope["data"]["echo"]["username"], "alice");
    // 客户端拿到的正文不能被日志中间件改写或脱敏。
    assert_eq!(envelope["data"]["echo"]["password"], "p@ss");
    assert_eq!(envelope["data"]["accessToken"], "issued-token");

    let logs = buffer.submission_records();
    assert_eq!(logs.len(), 1, "一次提交只写一条日志记录");
    let fields = &logs[0]["fields"];
    assert_eq!(fields["request_id"], request_id);
    assert_eq!(fields["method"], "POST");
    assert_eq!(fields["path"], "/api/v1/demo");
    assert_eq!(fields["query"], "page=2");
    assert_eq!(fields["status"], 200);

    let params: Value = serde_json::from_str(fields["params"].as_str().unwrap()).unwrap();
    assert_eq!(params["username"], "alice");
    assert_eq!(params["password"], "***");

    let returned: Value = serde_json::from_str(fields["response"].as_str().unwrap()).unwrap();
    assert_eq!(returned["code"], 200);
    assert_eq!(returned["requestId"], request_id);
    assert_eq!(returned["data"]["echo"]["password"], "***");
    assert_eq!(returned["data"]["accessToken"], "***");

    let raw = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(!raw.contains("p@ss"), "日志不能包含明文密码：{raw}");
    assert!(!raw.contains("issued-token"), "日志不能包含明文令牌：{raw}");
}

#[tokio::test]
async fn skips_logging_when_debug_is_disabled() {
    let buffer = SharedBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let response = app()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/demo")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"username":"alice"}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let envelope: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(envelope["data"]["echo"]["username"], "alice");

    assert!(
        buffer.submission_records().is_empty(),
        "info 级别不应写前端提交日志"
    );
}

#[tokio::test]
async fn logs_upgrade_response_without_buffering_body() {
    let buffer = SharedBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    async fn upgrading() -> impl IntoResponse {
        let chunks = stream::iter(vec![Ok::<Bytes, io::Error>(Bytes::from_static(
            b"upgrade-body",
        ))]);
        (StatusCode::SWITCHING_PROTOCOLS, Body::from_stream(chunks))
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let router = Router::new()
        .route("/api/v1/ws", get(upgrading))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/v1/ws?ticket=abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        &body[..],
        b"upgrade-body",
        "101 响应体不能被请求日志缓冲或消费"
    );

    let logs = buffer.submission_records();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0]["fields"]["status"], 101);
    assert_eq!(logs[0]["fields"]["response"], "<upgrade>");
}

#[tokio::test]
async fn passes_through_streamed_and_non_json_bodies_in_debug_mode() {
    let buffer = SharedBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(buffer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    async fn streamed() -> impl IntoResponse {
        let chunks = stream::iter(vec![
            Ok::<Bytes, io::Error>(Bytes::from_static(b"chunk-1;")),
            Ok(Bytes::from_static(b"chunk-2")),
        ]);
        (
            [(header::CONTENT_TYPE, "application/json")],
            Body::from_stream(chunks),
        )
    }

    async fn upload(body: Bytes) -> Json<Value> {
        Json(json!({ "size": body.len() }))
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let router = Router::new()
        .route("/api/v1/stream", get(streamed))
        .route("/api/v1/upload", post(upload))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    // 长度未知的流式 JSON 响应：正文原样透传，只记录占位说明。
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"chunk-1;chunk-2");

    // 非 JSON 请求体（如文件上传）：正文原样透传，只记录 Content-Type 占位。
    let payload = b"--boundary\r\nfile-bytes\r\n--boundary--".to_vec();
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/upload")
                .header(
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=boundary",
                )
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["size"], payload.len());

    let logs = buffer.submission_records();
    assert_eq!(logs.len(), 2);

    assert_eq!(logs[0]["fields"]["path"], "/api/v1/stream");
    assert_eq!(logs[0]["fields"]["response"], "<streamed>");
    assert_eq!(logs[0]["fields"]["params"], "null");

    assert_eq!(logs[1]["fields"]["path"], "/api/v1/upload");
    assert_eq!(
        logs[1]["fields"]["params"],
        "<multipart/form-data; boundary=boundary>"
    );
}
