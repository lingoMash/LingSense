//! 连接级代理测试：对话与探活的出站请求经配置代理转发并携带代理鉴权头。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use lingsense_llm::{
    ChatEvent, ChatModel, ChatRequest, ConnectionProbeConfig, OpenAiChatModel, OpenAiModelConfig,
    ProbeState, probe_connection,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// 代理桩捕获的请求摘要。
#[derive(Debug, Clone)]
struct ProxyCapture {
    /// 请求行（含绝对 URI 的请求目标）。
    first_line: String,
    /// 代理鉴权请求头。
    proxy_authorization: Option<String>,
}

/// 启动只服务单次 HTTP 转发的最小代理桩，返回带凭据的代理地址。
async fn spawn_proxy(
    body: String,
    content_type: &'static str,
    capture: Arc<Mutex<Vec<ProxyCapture>>>,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定代理端口失败");
    let addr = listener.local_addr().expect("读取代理地址失败");
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let capture = Arc::clone(&capture);
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0_u8; 2048];
                let Some(header_end) = read_until_headers(&mut socket, &mut buf, &mut chunk).await
                else {
                    return;
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_length = head
                    .to_ascii_lowercase()
                    .split("content-length:")
                    .nth(1)
                    .and_then(|rest| rest.split("\r\n").next())
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                while buf.len() < header_end + content_length {
                    let Ok(read) = socket.read(&mut chunk).await else {
                        break;
                    };
                    if read == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                }
                let mut lines = head.split("\r\n");
                let first_line = lines.next().unwrap_or_default().to_owned();
                let proxy_authorization = lines.clone().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("proxy-authorization")
                        .then(|| value.trim().to_owned())
                });
                capture.lock().expect("捕获锁").push(ProxyCapture {
                    first_line,
                    proxy_authorization,
                });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    (format!("http://user:pass@{addr}"), handle)
}

/// 读取到请求头结束位置，返回头块末尾偏移。
async fn read_until_headers(
    socket: &mut tokio::net::TcpStream,
    buf: &mut Vec<u8>,
    chunk: &mut [u8],
) -> Option<usize> {
    loop {
        if let Some(index) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            return Some(index + 4);
        }
        let read = socket.read(chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..read]);
    }
}

#[tokio::test]
async fn connection_probe_uses_configured_proxy() {
    let capture = Arc::new(Mutex::new(Vec::new()));
    let (proxy_url, handle) = spawn_proxy(
        r#"{"data":[]}"#.to_owned(),
        "application/json",
        Arc::clone(&capture),
    )
    .await;
    let result = probe_connection(ConnectionProbeConfig {
        format: "openai".to_owned(),
        base_url: "http://127.0.0.1:9/v1".to_owned(),
        api_key: "sk-test".to_owned(),
        proxy_url: Some(proxy_url),
        timeout: Duration::from_secs(2),
        fallback_model: None,
    })
    .await;
    assert_eq!(result.state, ProbeState::Reachable);
    let captured = capture.lock().expect("读取捕获");
    assert_eq!(captured.len(), 1);
    assert_eq!(
        captured[0].first_line,
        "GET http://127.0.0.1:9/v1/models HTTP/1.1"
    );
    assert!(
        captured[0]
            .proxy_authorization
            .as_deref()
            .is_some_and(|value| value.starts_with("Basic ")),
        "带凭据代理应携带 Proxy-Authorization"
    );
    handle.abort();
}

#[tokio::test]
async fn chat_adapter_streams_through_configured_proxy() {
    let capture = Arc::new(Mutex::new(Vec::new()));
    let body = concat!(
        "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"test-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    )
    .to_owned();
    let (proxy_url, handle) = spawn_proxy(body, "text/event-stream", Arc::clone(&capture)).await;
    let model = OpenAiChatModel::new(OpenAiModelConfig {
        base_url: "http://127.0.0.1:9/v1".to_owned(),
        api_key: "sk-test".to_owned(),
        name: "test-model".to_owned(),
        timeout: Duration::from_secs(2),
        proxy_url: Some(proxy_url),
    })
    .expect("带代理的模型客户端应可构造");
    let events = model
        .stream_chat(ChatRequest::new("hi"))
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
                input_tokens: 0,
                output_tokens: 0,
                estimated: true
            },
            ChatEvent::Done {
                finish_reason: "stop".to_owned()
            },
        ]
    );
    let captured = capture.lock().expect("读取捕获");
    assert_eq!(captured.len(), 1);
    assert_eq!(
        captured[0].first_line,
        "POST http://127.0.0.1:9/v1/chat/completions HTTP/1.1"
    );
    drop(captured);
    handle.abort();
}
