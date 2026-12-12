//! request_id 透传：请求头 → 响应头 → 错误信封。

use axum::Router;
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{Request, StatusCode};
use axum::middleware;
use axum::routing::get;
use http_body_util::BodyExt;
use lingsense_api::error::ApiError;
use lingsense_api::request_id::{self, REQUEST_ID_HEADER, RequestId};
use lingsense_core::error::ErrorCode;
use tower::ServiceExt;

/// 与真实路由同构：错误处理器 + 请求标识中间件。
fn app() -> Router {
    async fn boom(Extension(request_id): Extension<RequestId>) -> ApiError {
        ApiError::new(&request_id, ErrorCode::NotFound, "不存在")
    }

    Router::new()
        .route("/boom", get(boom))
        .fallback(boom)
        .layer(middleware::from_fn(request_id::layer))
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
    assert_eq!(json["error"]["code"], "not_found");
    assert_eq!(json["error"]["request_id"], "req-abc");
    assert_eq!(json["error"]["retryable"], false);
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
    assert_eq!(header.len(), 36, "应为 UUIDv7 文本形式");

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"]["request_id"], header);
}
