//! 统一响应信封：成功 `{ code, data, requestId }`、失败同层错误信封、204 转为 200。

use axum::Router;
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{Request, StatusCode};
use axum::middleware;
use axum::routing::{get, post};
use axum::{Json, response::IntoResponse};
use http_body_util::BodyExt;
use lingsense_api::envelope;
use lingsense_api::error::ApiError;
use lingsense_api::locale::RequestLocale;
use lingsense_api::request_id::{self, REQUEST_ID_HEADER, RequestId};
use lingsense_core::error::ErrorCode;
use lingsense_core::id::IdGenerator;
use serde_json::{Value, json};
use tower::ServiceExt;

/// 与真实路由同构：业务路由 + 成功信封 + 请求标识中间件。
fn app() -> Router {
    async fn ok() -> Json<Value> {
        Json(json!({ "name": "demo" }))
    }

    async fn empty() -> StatusCode {
        StatusCode::NO_CONTENT
    }

    async fn boom(
        Extension(request_id): Extension<RequestId>,
        RequestLocale(locale): RequestLocale,
    ) -> impl IntoResponse {
        ApiError::new(&request_id, ErrorCode::NotFound, locale)
    }

    async fn healthz() -> Json<Value> {
        Json(json!({ "status": "ok" }))
    }

    let ids = IdGenerator::new(0).expect("valid node id");
    Router::new()
        .route("/api/v1/demo", get(ok))
        .route("/api/v1/empty", post(empty))
        .route("/api/v1/boom", get(boom))
        .route("/healthz", get(healthz))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn wraps_success_json_with_shared_envelope() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/demo")
                .header(REQUEST_ID_HEADER, "req-ok")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["code"], 200);
    assert_eq!(json["data"]["name"], "demo");
    assert_eq!(json["requestId"], "req-ok");
}

#[tokio::test]
async fn converts_no_content_to_null_data_envelope() {
    let response = app()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/empty")
                .header(REQUEST_ID_HEADER, "req-empty")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["code"], 200);
    assert!(json["data"].is_null());
    assert_eq!(json["requestId"], "req-empty");
}

#[tokio::test]
async fn error_envelope_shares_top_level_code_and_request_id() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/boom")
                .header(REQUEST_ID_HEADER, "req-err")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let json = body_json(response).await;
    assert_eq!(json["code"], 404);
    assert_eq!(json["error_code"], "not_found");
    assert_eq!(json["requestId"], "req-err");
    assert!(json.get("data").is_none());
}

#[tokio::test]
async fn leaves_ops_endpoints_unwrapped() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["status"], "ok");
    assert!(json.get("data").is_none());
}
