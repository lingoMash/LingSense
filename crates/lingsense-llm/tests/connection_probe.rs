//! 连接探活测试：列模型 2xx、鉴权失败、回退最小对话、网络与超时、无模型可回退与凭据卫生。

use std::time::Duration;

use lingsense_llm::{
    ConnectionProbeConfig, ProbeReason, ProbeResult, ProbeState, probe_connection,
};
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 测试用明文密钥；断言它不出现在 URL 与错误摘要中。
const SECRET: &str = "sk-secret-probe-key-9f3a";

fn config(format: &str, base_url: String, fallback: Option<&str>) -> ConnectionProbeConfig {
    ConnectionProbeConfig {
        format: format.to_owned(),
        base_url,
        api_key: SECRET.to_owned(),
        proxy_url: None,
        timeout: Duration::from_secs(2),
        fallback_model: fallback.map(str::to_owned),
    }
}

async fn mount_list(server: &MockServer, format: &str, status: u16) {
    let request = match format {
        "openai" => Mock::given(method("GET")).and(path("/models")),
        "anthropic" => Mock::given(method("GET"))
            .and(path("/v1/models"))
            .and(header("x-api-key", SECRET))
            .and(header("anthropic-version", "2023-06-01")),
        "gemini" => Mock::given(method("GET"))
            .and(path("/v1beta/models"))
            .and(header("x-goog-api-key", SECRET)),
        other => panic!("未知协议族：{other}"),
    };
    let request = if format == "openai" {
        request.and(header("authorization", format!("Bearer {SECRET}")))
    } else {
        request
    };
    let mut response = ResponseTemplate::new(status);
    if status >= 400 {
        response = response
            .insert_header("content-type", "application/json")
            .set_body_json(json!({ "error": { "message": format!("bad key {SECRET}") } }));
    } else {
        response = response.set_body_json(json!({ "data": [] }));
    }
    request.respond_with(response).expect(1).mount(server).await;
}

async fn mount_minimal_chat(server: &MockServer, format: &str, model: &str, status: u16) {
    let (mock, body_fragment) = match format {
        "openai" => (
            Mock::given(method("POST"))
                .and(path("/chat/completions"))
                .and(header("authorization", format!("Bearer {SECRET}"))),
            "\"max_tokens\":1",
        ),
        "anthropic" => (
            Mock::given(method("POST"))
                .and(path("/v1/messages"))
                .and(header("x-api-key", SECRET))
                .and(header("anthropic-version", "2023-06-01")),
            "\"max_tokens\":1",
        ),
        "gemini" => (
            Mock::given(method("POST"))
                .and(path(format!("/v1beta/models/{model}:generateContent")))
                .and(header("x-goog-api-key", SECRET)),
            "\"maxOutputTokens\":1",
        ),
        other => panic!("未知协议族：{other}"),
    };
    let mock = mock.and(wiremock::matchers::body_string_contains(body_fragment));
    let response = if status >= 400 {
        ResponseTemplate::new(status)
            .insert_header("content-type", "application/json")
            .set_body_json(json!({ "error": { "message": format!("failed with {SECRET}") } }))
    } else {
        ResponseTemplate::new(status).set_body_json(json!({ "ok": true }))
    };
    mock.respond_with(response).expect(1).mount(server).await;
}

fn assert_no_secret(result: &ProbeResult) {
    if let Some(error) = &result.error {
        assert!(!error.contains(SECRET), "错误摘要泄露密钥：{error}");
    }
}

#[tokio::test]
async fn list_models_2xx_is_reachable_for_all_formats() {
    for format in ["openai", "anthropic", "gemini"] {
        let server = MockServer::start().await;
        mount_list(&server, format, 200).await;
        let result = probe_connection(config(format, server.uri(), None)).await;
        assert_eq!(result.state, ProbeState::Reachable, "协议族：{format}");
        assert_eq!(result.reason, None, "协议族：{format}");
        assert_eq!(result.error, None, "协议族：{format}");
        assert!(result.latency_ms >= 0, "协议族：{format}");
    }
}

#[tokio::test]
async fn auth_failures_map_to_auth_failed_and_redact_key() {
    for status in [401_u16, 403_u16] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", status).await;
        let result = probe_connection(config("openai", server.uri(), Some("m-1"))).await;
        assert_eq!(result.state, ProbeState::Unreachable, "HTTP {status}");
        assert_eq!(
            result.reason,
            Some(ProbeReason::AuthFailed),
            "HTTP {status}"
        );
        let error = result.error.as_deref().expect("失败应有错误摘要");
        assert!(
            error.contains(&status.to_string()),
            "摘要应保留状态码：{error}"
        );
        assert_no_secret(&result);
        assert!(error.contains("***"), "摘要应脱敏密钥：{error}");
    }
}

#[tokio::test]
async fn list_not_found_falls_back_to_minimal_chat_success() {
    let server = MockServer::start().await;
    mount_list(&server, "openai", 404).await;
    mount_minimal_chat(&server, "openai", "fallback-model", 200).await;

    let result = probe_connection(config("openai", server.uri(), Some("fallback-model"))).await;
    assert_eq!(result.state, ProbeState::Reachable);
    assert_eq!(result.reason, None);
    assert_eq!(result.error, None);
}

#[tokio::test]
async fn fallback_minimal_chat_failures_map_to_reasons() {
    // 404：模型不存在；500：协议（未预期）错误。
    for (status, expected) in [
        (404_u16, ProbeReason::ModelNotFound),
        (500_u16, ProbeReason::ProtocolError),
    ] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", 404).await;
        let mock = Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(json!({ "error": format!("bad model {SECRET}") })),
            )
            .expect(1);
        mock.mount(&server).await;

        let result = probe_connection(config("openai", server.uri(), Some("fallback-model"))).await;
        assert_eq!(result.state, ProbeState::Unreachable, "HTTP {status}");
        assert_eq!(result.reason, Some(expected), "HTTP {status}");
        assert_no_secret(&result);
    }
}

#[tokio::test]
async fn missing_list_endpoint_without_fallback_is_unknown() {
    for status in [404_u16, 405_u16, 501_u16] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", status).await;
        let result = probe_connection(config("openai", server.uri(), None)).await;
        assert_eq!(result.state, ProbeState::Unknown, "HTTP {status}");
        assert_eq!(
            result.reason,
            Some(ProbeReason::Unsupported),
            "HTTP {status}"
        );
        let error = result.error.as_deref().expect("未知结论应说明原因");
        assert!(error.contains("no active model"), "原因摘要：{error}");
        assert_no_secret(&result);
    }
}

#[tokio::test]
async fn unsupported_list_status_falls_back_to_minimal_chat() {
    for status in [405_u16, 501_u16] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", status).await;
        mount_minimal_chat(&server, "openai", "fallback-model", 200).await;
        let result = probe_connection(config("openai", server.uri(), Some("fallback-model"))).await;
        assert_eq!(result.state, ProbeState::Reachable, "HTTP {status}");
        assert_eq!(result.reason, None, "HTTP {status}");
    }
}

#[tokio::test]
async fn transport_failures_map_to_endpoint_unreachable_or_timeout() {
    // 网络错误：接受连接后立即关闭，模拟上游连接中断。
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("应能绑定本地端口");
    let addr = listener.local_addr().expect("应能读取本地地址");
    let accept = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    let refused = probe_connection(config("openai", format!("http://{addr}"), None)).await;
    accept.abort();
    assert_eq!(refused.state, ProbeState::Unreachable);
    assert_eq!(refused.reason, Some(ProbeReason::EndpointUnreachable));

    // 上游延迟超过连接超时。
    let slow = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(json!({ "data": [] })),
        )
        .mount(&slow)
        .await;
    let mut timed = config("openai", slow.uri(), None);
    timed.timeout = Duration::from_millis(80);
    let result = probe_connection(timed).await;
    assert_eq!(result.state, ProbeState::Unreachable);
    assert_eq!(result.reason, Some(ProbeReason::Timeout));
}

#[tokio::test]
async fn format_specific_fallback_requests_carry_auth_and_max_tokens() {
    for (format, model, status) in [
        ("anthropic", "claude-fallback", 404_u16),
        ("gemini", "gemini-fallback", 405_u16),
    ] {
        let server = MockServer::start().await;
        mount_list(&server, format, status).await;
        mount_minimal_chat(&server, format, model, 200).await;
        let result = probe_connection(config(format, server.uri(), Some(model))).await;
        assert_eq!(result.state, ProbeState::Reachable, "协议族：{format}");
    }
}

#[tokio::test]
async fn gemini_keeps_key_out_of_url_and_tolerates_version_suffix() {
    let server = MockServer::start().await;
    mount_list(&server, "gemini", 200).await;
    let result = probe_connection(config("gemini", format!("{}/v1beta", server.uri()), None)).await;
    assert_eq!(result.state, ProbeState::Reachable);
    let requests = server
        .received_requests()
        .await
        .expect("应能读取已接收请求");
    assert_eq!(requests.len(), 1);
    let uri = requests[0].url.to_string();
    assert!(!uri.contains(SECRET), "Gemini 密钥不得出现在 URL：{uri}");
    assert!(!uri.contains("key="), "Gemini 密钥不得作为查询参数：{uri}");
    assert_eq!(
        requests[0]
            .headers
            .get("x-goog-api-key")
            .and_then(|value| value.to_str().ok()),
        Some(SECRET)
    );
}

#[tokio::test]
async fn credential_optional_connection_probes_without_auth_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })))
        .expect(1)
        .mount(&server)
        .await;
    let mut optional = config("openai", server.uri(), None);
    optional.api_key = String::new();
    let result = probe_connection(optional).await;
    assert_eq!(result.state, ProbeState::Reachable);
    let requests = server
        .received_requests()
        .await
        .expect("应能读取已接收请求");
    assert!(
        requests[0].headers.get("authorization").is_none(),
        "免认证连接不应携带 Authorization 头"
    );
}

#[tokio::test]
async fn unsupported_format_is_unreachable_with_unsupported_reason() {
    let result = probe_connection(config("grpc", "http://127.0.0.1:1".to_owned(), None)).await;
    assert_eq!(result.state, ProbeState::Unreachable);
    assert_eq!(result.reason, Some(ProbeReason::Unsupported));
}
