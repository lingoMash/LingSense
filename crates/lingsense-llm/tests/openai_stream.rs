//! OpenAI 兼容流式适配测试：事件顺序、用量汇总与上游错误映射。
//!
//! 真实供应商 smoke 需要凭据，默认忽略：
//! `LINGSENSE_MODEL_API_KEY=... cargo test -p lingsense-llm -- --ignored real_provider_smoke`

use std::time::Duration;

use futures::StreamExt;
use lingsense_llm::{
    ChatEvent, ChatImage, ChatModel, ChatRequest, LlmError, OpenAiChatModel, OpenAiModelConfig,
};
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 构造指向 mock 的模型客户端。
fn model(server: &MockServer, timeout: Duration) -> OpenAiChatModel {
    OpenAiChatModel::new(OpenAiModelConfig {
        base_url: server.uri(),
        api_key: "test-key".to_owned(),
        name: "test-model".to_owned(),
        timeout,
        proxy_url: None,
    })
    .expect("模型客户端应可构造")
}

/// 拼装 OpenAI SSE 响应体。
fn sse_body(chunks: &[&str]) -> String {
    let mut body = String::new();
    for chunk in chunks {
        body.push_str("data: ");
        body.push_str(chunk);
        body.push_str("\n\n");
    }
    body.push_str("data: [DONE]\n\n");
    body
}

/// 挂载固定流式响应。
async fn mount_stream(server: &MockServer, body: String) {
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(server)
        .await;
}

/// 收集流中的全部事件。
async fn collect_events(model: &OpenAiChatModel) -> Vec<ChatEvent> {
    let stream = model
        .stream_chat(ChatRequest::new("hi"))
        .await
        .expect("流创建应成功");
    stream
        .map(|item| item.expect("流事件不应失败"))
        .collect()
        .await
}

#[tokio::test]
async fn streams_text_usage_and_done_in_order() {
    let server = MockServer::start().await;
    mount_stream(
        &server,
        sse_body(&[
            r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":" world"},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            r#"{"id":"chatcmpl-1","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2,"total_tokens":9}}"#,
        ]),
    )
    .await;

    let events = collect_events(&model(&server, Duration::from_secs(2))).await;
    assert_eq!(
        events,
        vec![
            ChatEvent::TextDelta {
                text: "Hello".to_owned()
            },
            ChatEvent::TextDelta {
                text: " world".to_owned()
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

#[tokio::test]
async fn normalizes_tool_call_before_usage_and_done() {
    let server = MockServer::start().await;
    mount_stream(
        &server,
        sse_body(&[
            r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"echo","arguments":""}}]},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"text\":\"hi\"}"}}]},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
            r#"{"id":"chatcmpl-2","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":3,"total_tokens":8}}"#,
        ]),
    )
    .await;

    let events = collect_events(&model(&server, Duration::from_secs(2))).await;
    assert_eq!(
        events,
        vec![
            ChatEvent::ToolCall {
                id: "call_1".to_owned(),
                name: "echo".to_owned(),
                arguments: r#"{"text":"hi"}"#.to_owned()
            },
            ChatEvent::Usage {
                input_tokens: 5,
                output_tokens: 3,
                estimated: false
            },
            ChatEvent::Done {
                finish_reason: "tool_calls".to_owned()
            },
        ]
    );
}

#[tokio::test]
async fn maps_rate_limit_and_server_errors_to_retryable_upstream() {
    for status in [429_u16, 500_u16] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(status)
                    .insert_header("content-type", "application/json")
                    .set_body_string(r#"{"error":{"message":"upstream failed"}}"#),
            )
            .mount(&server)
            .await;

        let mut stream = model(&server, Duration::from_secs(2))
            .stream_chat(ChatRequest::new("hi"))
            .await
            .expect("流创建应成功");
        let error = loop {
            match stream.next().await {
                Some(Err(error)) => break error,
                Some(Ok(_)) => {}
                None => panic!("HTTP {status} 应返回错误事件"),
            }
        };
        assert!(
            matches!(
                error,
                LlmError::Upstream {
                    status: Some(code),
                    retryable: true,
                    ..
                } if code == status
            ),
            "HTTP {status} 应映射为可重试的 upstream 错误"
        );
    }
}

#[tokio::test]
async fn maps_stalled_stream_to_retryable_upstream_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(500))
                .set_body_raw(sse_body(&[]), "text/event-stream"),
        )
        .mount(&server)
        .await;

    let mut stream = model(&server, Duration::from_millis(100))
        .stream_chat(ChatRequest::new("hi"))
        .await
        .expect("流创建应成功");
    let error = loop {
        match stream.next().await {
            Some(Err(error)) => break error,
            Some(Ok(_)) => {}
            None => panic!("超时应返回错误事件"),
        }
    };
    assert!(
        matches!(
            error,
            LlmError::Upstream {
                retryable: true,
                ..
            }
        ),
        "超时应映射为可重试的 upstream 错误"
    );
}

#[tokio::test]
async fn sends_image_parts_in_user_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("data:image/png;base64,abcd"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            sse_body(&[
                r#"{"id":"chatcmpl-img","object":"chat.completion.chunk","created":1,"model":"test-model","choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}"#,
            ]),
            "text/event-stream",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let request = ChatRequest::new("describe the image").with_images(vec![ChatImage {
        media_type: "image/png".to_owned(),
        base64: "abcd".to_owned(),
    }]);
    let events = model(&server, Duration::from_secs(2))
        .stream_chat(request)
        .await
        .expect("流创建应成功")
        .map(|item| item.expect("流事件不应失败"))
        .collect::<Vec<_>>()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        ChatEvent::TextDelta { text } if text == "ok"
    )));
}

#[tokio::test]
#[ignore = "需要真实供应商凭据：LINGSENSE_MODEL_API_KEY / LINGSENSE_MODEL_BASE_URL / LINGSENSE_MODEL_NAME"]
async fn real_provider_smoke() {
    let base_url = std::env::var("LINGSENSE_MODEL_BASE_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1".to_owned());
    let api_key = std::env::var("LINGSENSE_MODEL_API_KEY").expect("需要 LINGSENSE_MODEL_API_KEY");
    let name = std::env::var("LINGSENSE_MODEL_NAME").unwrap_or_else(|_| "gpt-4o-mini".to_owned());

    let model = OpenAiChatModel::new(OpenAiModelConfig {
        base_url,
        api_key,
        name,
        timeout: Duration::from_secs(30),
        proxy_url: None,
    })
    .expect("模型客户端应可构造");
    let mut stream = model
        .stream_chat(ChatRequest::new("Say hello in one word."))
        .await
        .expect("流创建应成功");

    let mut text = String::new();
    while let Some(item) = stream.next().await {
        match item.expect("流式调用失败") {
            ChatEvent::TextDelta { text: delta } => text.push_str(&delta),
            ChatEvent::Done { .. } => break,
            _ => {}
        }
    }
    assert!(!text.trim().is_empty(), "真实供应商应返回非空文本");
}
