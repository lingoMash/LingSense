//! request_id 透传与错误文案语言协商：请求头 → 响应头 → 错误信封。

use axum::Router;
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::routing::{get, post};
use http_body_util::BodyExt;
use lingsense_api::error::{ApiError, ApiJson};
use lingsense_api::locale::RequestLocale;
use lingsense_api::request_id::{self, REQUEST_ID_HEADER, RequestId};
use lingsense_core::error::ErrorCode;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use tower::ServiceExt;

/// 与真实路由同构：错误处理器 + 请求标识中间件。
fn app() -> Router {
    async fn boom(
        Extension(request_id): Extension<RequestId>,
        RequestLocale(locale): RequestLocale,
    ) -> ApiError {
        ApiError::new(&request_id, ErrorCode::NotFound, locale)
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    Router::new()
        .route("/boom", get(boom))
        .fallback(boom)
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

#[tokio::test]
async fn echoes_supplied_request_id_in_header_and_body() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/boom")
                .header(REQUEST_ID_HEADER, "req-abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        response.headers().get(REQUEST_ID_HEADER).unwrap(),
        "req-abc"
    );

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["code"], 404);
    assert_eq!(json["error_code"], "not_found");
    assert_eq!(json["requestId"], "req-abc");
    assert_eq!(json["retryable"], false);
}

#[tokio::test]
async fn localizes_error_message_from_accept_language() {
    let cases = [
        (None, "资源不存在"),
        (Some("zh-CN,zh;q=0.9"), "资源不存在"),
        (Some("en-US,en;q=0.9"), "Resource not found"),
        (Some("fr-FR"), "资源不存在"),
    ];

    for (accept_language, expected) in cases {
        let mut request = Request::builder().uri("/boom");
        if let Some(value) = accept_language {
            request = request.header(header::ACCEPT_LANGUAGE, value);
        }
        let response = app()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();

        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["message"], expected, "用例：{accept_language:?}");
    }
}

#[tokio::test]
async fn generates_request_id_when_header_is_invalid() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/boom")
                .header(REQUEST_ID_HEADER, "bad id")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let header = response
        .headers()
        .get(REQUEST_ID_HEADER)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_ne!(header, "bad id");
    assert!(
        header.parse::<SnowflakeId>().is_ok(),
        "应为雪花 ID 文本：{header}"
    );

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["requestId"], header);
}

#[tokio::test]
async fn rejects_invalid_json_with_error_envelope() {
    #[derive(serde::Deserialize)]
    struct Payload {
        #[allow(dead_code)]
        name: String,
    }

    async fn accept(_payload: ApiJson<Payload>) -> StatusCode {
        StatusCode::NO_CONTENT
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    let app = Router::new()
        .route("/accept", post(accept))
        .layer(middleware::from_fn_with_state(ids, request_id::layer));

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/accept")
                .header(header::CONTENT_TYPE, "application/json")
                .header(REQUEST_ID_HEADER, "req-json")
                .body(Body::from(r#"{"name": 1}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["code"], 400);
    assert_eq!(json["error_code"], "invalid_arguments");
    assert_eq!(json["requestId"], "req-json");
    assert_eq!(json["details"]["reason"], "invalid_json");
}
