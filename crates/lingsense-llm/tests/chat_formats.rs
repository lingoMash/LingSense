//! 三种协议族的对话适配测试：Anthropic 与 Gemini 各有一条最小流式归一化用例。

use std::time::Duration;

use futures::StreamExt;
use lingsense_llm::{
    AnthropicChatModel, AnthropicModelConfig, ChatEvent, ChatModel, ChatRequest, GeminiChatModel,
    GeminiModelConfig, LlmError,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn anthropic_streams_text_usage_and_done() {
    let server = MockServer::start().await;
    let frames = [
        r#"{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-test","stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":5,"output_tokens":1}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":3}}"#,
        r#"{"type":"message_stop"}"#,
    ];
    let body: String = frames
        .iter()
        .map(|frame| format!("data: {frame}\n\n"))
        .collect();
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "test-key"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;

    let model = AnthropicChatModel::new(AnthropicModelConfig {
        base_url: server.uri(),
        api_key: "test-key".to_owned(),
        name: "claude-test".to_owned(),
        timeout: Duration::from_secs(2),
        proxy_url: None,
    })
    .expect("模型客户端应可构造");
    assert_eq!(model.provider(), "anthropic");
    assert_eq!(model.model(), "claude-test");

    let request = ChatRequest {
        prompt: "hi".to_owned(),
        images: Vec::new(),
        max_tokens: Some(16),
        temperature: None,
    };
    let events = model
        .stream_chat(request)
        .await
        .expect("流创建应成功")
        .map(|item| item.expect("流事件不应失败"))
        .collect::<Vec<_>>()
        .await;
    assert_eq!(
        events,
        vec![
            ChatEvent::TextDelta {
                text: "Hello".to_owned()
            },
            ChatEvent::Usage {
                input_tokens: 5,
                output_tokens: 3,
                estimated: false
            },
            ChatEvent::Done {
                finish_reason: "stop".to_owned()
            },
        ]
    );
}

#[tokio::test]
async fn gemini_streams_text_usage_and_done() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hello\"}],\"role\":\"model\"},\"finishReason\":\"STOP\",\"index\":0}]}\n\n",
        "data: {\"usageMetadata\":{\"promptTokenCount\":7,\"candidatesTokenCount\":2,\"totalTokenCount\":9}}\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-test:streamGenerateContent"))
        .and(header("x-goog-api-key", "test-key"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;

    let model = GeminiChatModel::new(GeminiModelConfig {
        base_url: server.uri(),
        api_key: "test-key".to_owned(),
        name: "gemini-test".to_owned(),
        timeout: Duration::from_secs(2),
        proxy_url: None,
    })
    .expect("模型客户端应可构造");
    assert_eq!(model.provider(), "gemini");

    let request = ChatRequest {
        prompt: "hi".to_owned(),
        images: Vec::new(),
        max_tokens: Some(16),
        temperature: None,
    };
    let events = model
        .stream_chat(request)
        .await
        .expect("流创建应成功")
        .map(|item| item.expect("流事件不应失败"))
        .collect::<Vec<_>>()
        .await;
    assert_eq!(
        events,
        vec![
            ChatEvent::TextDelta {
                text: "Hello".to_owned()
            },
            ChatEvent::Usage {
                input_tokens: 7,
                output_tokens: 2,
                estimated: false
            },
            ChatEvent::Done {
                finish_reason: "stop".to_owned()
            },
        ]
    );
}

#[test]
fn rejects_invalid_anthropic_and_gemini_configs() {
    let cases: Vec<(Result<(), LlmError>, &str)> = vec![
        (
            AnthropicChatModel::new(AnthropicModelConfig {
                base_url: String::new(),
                api_key: "key".to_owned(),
                name: "model".to_owned(),
                timeout: Duration::from_secs(1),
                proxy_url: None,
            })
            .map(|_| ()),
            "anthropic 空端点",
        ),
        (
            GeminiChatModel::new(GeminiModelConfig {
                base_url: "https://example.com".to_owned(),
                api_key: String::new(),
                name: "model".to_owned(),
                timeout: Duration::from_secs(1),
                proxy_url: None,
            })
            .map(|_| ()),
            "gemini 空密钥",
        ),
        (
            GeminiChatModel::new(GeminiModelConfig {
                base_url: "https://example.com".to_owned(),
                api_key: "key".to_owned(),
                name: "model".to_owned(),
                timeout: Duration::ZERO,
                proxy_url: None,
            })
            .map(|_| ()),
            "gemini 零超时",
        ),
    ];
    for (result, label) in cases {
        assert!(
            matches!(result, Err(LlmError::Configuration(_))),
            "{label} 应被拒绝"
        );
    }
}
