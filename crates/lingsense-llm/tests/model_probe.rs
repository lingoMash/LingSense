//! 模型探活测试：可答、仅连接可达、不可达、非对话类型与各协议最小对话鉴权头。

use std::time::Duration;

use lingsense_llm::{
    ModelProbeConfig, ModelProbeResult, ModelProbeState, ProbeReason, probe_model,
};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 测试用明文密钥；断言它不出现在 URL 与错误摘要中。
const SECRET: &str = "sk-secret-model-key-7c1e";

fn config(format: &str, base_url: String, model_type: &str) -> ModelProbeConfig {
    ModelProbeConfig {
        format: format.to_owned(),
        base_url,
        api_key: SECRET.to_owned(),
        proxy_url: None,
        timeout: Duration::from_secs(2),
        model: "probe-model".to_owned(),
        model_type: model_type.to_owned(),
    }
}

fn list_path(format: &str) -> String {
    match format {
        "openai" => "/models".to_owned(),
        "anthropic" => "/v1/models".to_owned(),
        "gemini" => "/v1beta/models".to_owned(),
        other => panic!("未知协议族：{other}"),
    }
}

async fn mount_list(server: &MockServer, format: &str, status: u16) {
    let mock = Mock::given(method("GET")).and(path(list_path(format)));
    let mock = match format {
        "openai" => mock.and(header("authorization", format!("Bearer {SECRET}"))),
        "anthropic" => mock
            .and(header("x-api-key", SECRET))
            .and(header("anthropic-version", "2023-06-01")),
        "gemini" => mock.and(header("x-goog-api-key", SECRET)),
        other => panic!("未知协议族：{other}"),
    };
    let response = if status >= 400 {
        ResponseTemplate::new(status)
            .insert_header("content-type", "application/json")
            .set_body_json(json!({ "error": { "message": format!("upstream echoed {SECRET}") } }))
    } else {
        ResponseTemplate::new(status).set_body_json(json!({ "data": [] }))
    };
    mock.respond_with(response).expect(1).mount(server).await;
}

async fn mount_minimal_chat(server: &MockServer, format: &str, status: u16) {
    let (mock, fragment) = match format {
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
                .and(path("/v1beta/models/probe-model:generateContent"))
                .and(header("x-goog-api-key", SECRET)),
            "\"maxOutputTokens\":1",
        ),
        other => panic!("未知协议族：{other}"),
    };
    let response = if status >= 400 {
        ResponseTemplate::new(status)
            .insert_header("content-type", "application/json")
            .set_body_json(json!({ "error": { "message": format!("model failed with {SECRET}") } }))
    } else {
        ResponseTemplate::new(status).set_body_json(json!({ "ok": true }))
    };
    mock.and(body_string_contains(fragment))
        .respond_with(response)
        .expect(1)
        .mount(server)
        .await;
}

fn assert_no_secret(result: &ModelProbeResult) {
    if let Some(error) = &result.error {
        assert!(!error.contains(SECRET), "说明或摘要泄露密钥：{error}");
    }
}

#[tokio::test]
async fn list_models_and_minimal_chat_success_is_answerable_for_all_formats() {
    for format in ["openai", "anthropic", "gemini"] {
        let server = MockServer::start().await;
        mount_list(&server, format, 200).await;
        mount_minimal_chat(&server, format, 200).await;
        let result = probe_model(config(format, server.uri(), "chat")).await;
        assert_eq!(
            result.state,
            ModelProbeState::Answerable,
            "协议族：{format}"
        );
        assert_eq!(result.reason, None, "协议族：{format}");
        assert_eq!(result.error, None, "协议族：{format}");
        assert!(result.latency_ms >= 0, "协议族：{format}");

        // Gemini 的最小对话 URL 不得携带明文密钥。
        if format == "gemini" {
            let requests = server
                .received_requests()
                .await
                .expect("应能读取已接收请求");
            for request in requests {
                let uri = request.url.to_string();
                assert!(!uri.contains(SECRET), "URL 不得包含密钥：{uri}");
            }
        }
    }
}

#[tokio::test]
async fn list_models_ok_and_chat_failure_is_auth_reachable() {
    for (status, expected) in [
        (404_u16, ProbeReason::ModelNotFound),
        (500_u16, ProbeReason::ProtocolError),
    ] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", 200).await;
        mount_minimal_chat(&server, "openai", status).await;
        let result = probe_model(config("openai", server.uri(), "chat")).await;
        assert_eq!(
            result.state,
            ModelProbeState::AuthReachable,
            "HTTP {status}"
        );
        assert_eq!(result.reason, Some(expected), "HTTP {status}");
        let error = result.error.as_deref().expect("未答应带说明");
        assert!(
            error.contains(&status.to_string()),
            "摘要应保留状态码：{error}"
        );
        assert_no_secret(&result);
    }
}

#[tokio::test]
async fn connection_failure_marks_model_unreachable_without_chat() {
    for status in [401_u16, 403_u16] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", status).await;
        // 连接不可达时不得再发最小对话。
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let result = probe_model(config("openai", server.uri(), "chat")).await;
        assert_eq!(result.state, ModelProbeState::Unreachable, "HTTP {status}");
        assert_eq!(
            result.reason,
            Some(ProbeReason::AuthFailed),
            "HTTP {status}"
        );
        assert_no_secret(&result);
    }

    // 传输层失败：端点不可达。
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("应能绑定本地端口");
    let addr = listener.local_addr().expect("应能读取本地地址");
    let accept = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    let result = probe_model(config("openai", format!("http://{addr}"), "chat")).await;
    accept.abort();
    assert_eq!(result.state, ModelProbeState::Unreachable);
    assert_eq!(result.reason, Some(ProbeReason::EndpointUnreachable));
}

#[tokio::test]
async fn non_chat_model_type_skips_minimal_chat_and_notes_unsupported() {
    for model_type in ["embedding", "rerank", "image", "audio"] {
        let server = MockServer::start().await;
        mount_list(&server, "openai", 200).await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let result = probe_model(config("openai", server.uri(), model_type)).await;
        assert_eq!(
            result.state,
            ModelProbeState::AuthReachable,
            "类型：{model_type}"
        );
        assert_eq!(
            result.reason,
            Some(ProbeReason::Unsupported),
            "类型：{model_type}"
        );
        let error = result.error.as_deref().expect("非对话类型应带说明");
        assert!(
            error.contains("does not support chat probe"),
            "说明应注明不支持对话探活：{error}"
        );
        assert_no_secret(&result);
    }
}

#[tokio::test]
async fn missing_list_endpoint_falls_back_to_chat_and_unknown_for_non_chat() {
    // 列模型接口不存在时，对话模型仍可通过最小对话判定可答。
    let server = MockServer::start().await;
    mount_list(&server, "openai", 404).await;
    let slow = MockServer::start().await;
    mount_list(&slow, "openai", 404).await;
    mount_minimal_chat(&slow, "openai", 200).await;
    let answered = probe_model(config("openai", slow.uri(), "chat")).await;
    assert_eq!(answered.state, ModelProbeState::Answerable);

    // 列模型接口不存在时，对话模型最小对话返回 404 → 仅连接可达，原因模型不存在。
    mount_minimal_chat(&server, "openai", 404).await;
    let missing_model = probe_model(config("openai", server.uri(), "chat")).await;
    assert_eq!(missing_model.state, ModelProbeState::AuthReachable);
    assert_eq!(missing_model.reason, Some(ProbeReason::ModelNotFound));

    // 非对话类型且列模型接口不可用：无法判定连接可达 → 未知。
    let unsupported = MockServer::start().await;
    mount_list(&unsupported, "openai", 405).await;
    let unknown = probe_model(config("openai", unsupported.uri(), "embedding")).await;
    assert_eq!(unknown.state, ModelProbeState::Unknown);
    assert_eq!(unknown.reason, Some(ProbeReason::Unsupported));
    assert_no_secret(&unknown);
}

#[tokio::test]
async fn chat_timeout_after_reachable_list_is_auth_reachable() {
    let server = MockServer::start().await;
    mount_list(&server, "openai", 200).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_json(json!({ "ok": true })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let mut timed = config("openai", server.uri(), "chat");
    timed.timeout = Duration::from_millis(80);
    let result = probe_model(timed).await;
    assert_eq!(result.state, ModelProbeState::AuthReachable);
    assert_eq!(result.reason, Some(ProbeReason::Timeout));
}

#[test]
fn model_probe_state_and_config_contract() {
    assert_eq!(ModelProbeState::Unknown.as_str(), "unknown");
    assert_eq!(ModelProbeState::Answerable.as_str(), "answerable");
    assert_eq!(ModelProbeState::AuthReachable.as_str(), "auth_reachable");
    assert_eq!(ModelProbeState::Unreachable.as_str(), "unreachable");

    let rendered = format!(
        "{:?}",
        ModelProbeConfig {
            format: "openai".to_owned(),
            base_url: "https://api.example.com/v1".to_owned(),
            api_key: SECRET.to_owned(),
            proxy_url: Some("http://user:proxy-secret@127.0.0.1:7890".to_owned()),
            timeout: Duration::from_secs(1),
            model: "probe-model".to_owned(),
            model_type: "chat".to_owned(),
        }
    );
    assert!(!rendered.contains(SECRET));
    assert!(rendered.contains("[redacted]"));
}
