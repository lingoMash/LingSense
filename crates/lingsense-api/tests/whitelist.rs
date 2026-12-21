//! 鉴权闸门：白名单路径免登录，其余请求必须携带有效令牌。

use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::Extension;
use axum::http::{Request, StatusCode, header};
use axum::middleware;
use axum::routing::get;
use axum::{Json, Router};
use http_body_util::BodyExt;
use lingsense_api::request_id;
use lingsense_api::whitelist::{self, Gate, UrlWhitelist};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCodeSet, UserVisibility,
};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use serde_json::{Value, json};
use tower::ServiceExt;

/// 有效令牌；其余令牌一律视为会话失效。
const VALID_TOKEN: &str = "good-token";
/// 认证通过时返回的会话 ID。
const SESSION_ID: i64 = 9;

/// 认证服务替身：只实现令牌校验，其余能力不被本用例触达。
struct StubAuth;

#[async_trait]
impl AuthService for StubAuth {
    async fn login(
        &self,
        _request: LoginRequest,
        _client: ClientInfo,
    ) -> Result<LoginSession, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn authenticate(&self, credential: Credential<'_>) -> Result<Principal, AuthError> {
        match credential {
            Credential::Bearer(VALID_TOKEN) => Ok(principal()),
            _ => Err(AuthError::SessionExpired),
        }
    }

    async fn authenticate_session(
        &self,
        _session_token_hash: &str,
    ) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout(&self, _principal: &Principal) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn logout_all(&self, _principal: &Principal) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn kick_out(
        &self,
        _actor: &Principal,
        _request: KickOutRequest,
    ) -> Result<u64, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn refresh_principal(&self, _principal: &Principal) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn principal_for_user(
        &self,
        _workspace_id: SnowflakeId,
        _user_id: SnowflakeId,
    ) -> Result<Principal, AuthError> {
        Err(AuthError::Unauthenticated)
    }

    async fn online_sessions(&self) -> Result<Vec<OnlineSession>, AuthError> {
        Ok(Vec::new())
    }

    async fn change_password(
        &self,
        _principal: &Principal,
        _request: ChangePasswordRequest,
    ) -> Result<(), AuthError> {
        Err(AuthError::Unauthenticated)
    }
}

/// 与真实路由同构：闸门在内、请求标识在外。
fn app(patterns: &[&str]) -> Router {
    let gate = Gate::new(
        Arc::new(UrlWhitelist::new(patterns.iter().copied())),
        Arc::new(StubAuth),
    );
    let ids = IdGenerator::new(0).expect("valid node id");
    Router::new()
        .route("/api/v1/public/report", get(public))
        .route("/api/v1/private", get(private))
        .route("/order/list", get(public))
        .route("/healthz", get(public))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn_with_state(ids, request_id::layer))
}

async fn public() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn private(Extension(principal): Extension<Principal>) -> Json<Value> {
    Json(json!({ "sessionId": principal.session_id().to_string() }))
}

fn principal() -> Principal {
    Principal::new(
        Subject::User {
            id: SnowflakeId::from(7),
            username: "tester".to_owned(),
            nickname: "测试用户".to_owned(),
            email: None,
        },
        SnowflakeId::from(1),
        Vec::new(),
        Vec::new(),
        ToolCodeSet::empty(),
        UserVisibility::all(),
        false,
        None,
        1,
        SnowflakeId::from(SESSION_ID),
        "token-hash".to_owned(),
        i64::MAX,
    )
}

/// 发起一次请求并返回状态码与 JSON 响应体。
///
/// 不设置 `Host` 头：白名单只看请求路径，与主机无关。
async fn send(app: Router, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().uri(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();

    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, json)
}

#[tokio::test]
async fn whitelisted_path_skips_authentication() {
    let (status, body) = send(app(&["/api/v1/public/*"]), "/api/v1/public/report", None).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
}

#[tokio::test]
async fn whitelisted_path_ignores_invalid_token() {
    let (status, _) = send(
        app(&["/api/v1/public/*"]),
        "/api/v1/public/report",
        Some("expired-token"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn multiple_entries_are_supported() {
    let whitelist = ["/order/*", "/biz/*"];
    let (status, _) = send(app(&whitelist), "/order/list", None).await;

    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn other_paths_require_a_token() {
    let (status, body) = send(app(&["/api/v1/public/*"]), "/api/v1/private", None).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");
}

#[tokio::test]
async fn valid_token_passes_the_gate() {
    let (status, body) = send(app(&[]), "/api/v1/private", Some(VALID_TOKEN)).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["sessionId"], SESSION_ID.to_string());
}

#[tokio::test]
async fn invalid_token_is_rejected() {
    let (status, body) = send(app(&[]), "/api/v1/private", Some("expired-token")).await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");
}

#[tokio::test]
async fn infra_paths_are_not_gated() {
    let (status, body) = send(app(&[]), "/healthz", None).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
}
