//! NATS 连接、JetStream 工作队列、core pub/sub 发布订阅与按消息 ID 去重发布。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_nats::Client;
use async_nats::jetstream::{self, message::AckKind, stream};
use futures::StreamExt;
use metrics::counter;
use url::Url;

use crate::error::MqError;

/// run 分发使用的 subject；调度与手动触发共用同一条队列。
pub const RUN_QUEUE_SUBJECT: &str = "runs.queued";
/// run 队列共享持久化消费者名。
pub const RUN_QUEUE_CONSUMER: &str = "lingsense-run-workers";
/// 消费者等待确认时长；处理期间由 worker 以 in-progress ack 续期。
const RUN_ACK_WAIT: Duration = Duration::from_secs(300);

/// NATS 连接与 JetStream 上下文句柄。
#[derive(Clone)]
pub struct Nats {
    client: Client,
    stream: String,
}

impl Nats {
    /// 建立连接；断线与重连事件进入日志与指标。
    ///
    /// 客户端不读取 URL 里的 userinfo，这里显式拆出用户名密码并去掉凭据，
    /// 避免凭据进入日志或随服务端发现列表扩散。
    pub async fn connect(url: &str, stream: &str) -> Result<Self, MqError> {
        let (credentials, endpoint) = split_credentials(url);
        let mut options = async_nats::ConnectOptions::new();
        if let Some((user, password)) = credentials {
            options = options.user_and_password(user, password);
        }

        // 客户端只在每次建立连接时发出 `Connected`，首个之后都视为重连。
        let first_connection = Arc::new(AtomicBool::new(true));
        let client = options
            .event_callback(move |event| {
                let first_connection = first_connection.clone();
                async move {
                    match event {
                        async_nats::Event::Connected => {
                            if first_connection.swap(false, Ordering::SeqCst) {
                                tracing::info!("NATS connected");
                            } else {
                                counter!("lingsense_nats_reconnects_total").increment(1);
                                tracing::warn!("NATS reconnected");
                            }
                        }
                        async_nats::Event::Disconnected => {
                            tracing::warn!("NATS connection lost");
                        }
                        other => tracing::debug!(?other, "NATS event"),
                    }
                }
            })
            .connect(endpoint)
            .await
            .map_err(|err| MqError::Connect(err.to_string()))?;
        Ok(Self {
            client,
            stream: stream.to_owned(),
        })
    }

    /// 确保工作队列流存在。
    pub async fn ensure_stream(&self) -> Result<(), MqError> {
        jetstream::new(self.client.clone())
            .get_or_create_stream(stream::Config {
                name: self.stream.clone(),
                subjects: vec![RUN_QUEUE_SUBJECT.to_owned()],
                retention: stream::RetentionPolicy::WorkQueue,
                storage: stream::StorageType::File,
                ..Default::default()
            })
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?;
        Ok(())
    }

    /// 按 `Nats-Msg-Id` 去重发布；同一 ID 在去重窗口内只落一条消息。
    pub async fn publish_with_id(
        &self,
        subject: &str,
        msg_id: &str,
        payload: Vec<u8>,
    ) -> Result<(), MqError> {
        let mut headers = async_nats::HeaderMap::new();
        headers.insert("Nats-Msg-Id", msg_id);
        jetstream::new(self.client.clone())
            .publish_with_headers(subject.to_owned(), headers, payload.into())
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?;
        Ok(())
    }

    /// 探活：把已缓冲的写入刷到服务端。
    pub async fn check(&self) -> Result<(), MqError> {
        self.client
            .flush()
            .await
            .map_err(|err| MqError::Connect(err.to_string()))
    }

    /// 发布 core NATS 消息（非 JetStream，不持久化）；待服务端写入后返回。
    ///
    /// 用于实时事件扇出与失效控制广播：订阅方离线时消息直接丢弃，由业务持久层兜底。
    pub async fn publish_core(&self, subject: &str, payload: &[u8]) -> Result<(), MqError> {
        self.client
            .publish(subject.to_owned(), payload.to_vec().into())
            .await
            .map_err(|err| MqError::Core(err.to_string()))?;
        self.client
            .flush()
            .await
            .map_err(|err| MqError::Connect(err.to_string()))
    }

    /// 订阅 core NATS 主题；返回前刷新订阅，确保随后发布的消息可被收到。
    pub async fn subscribe_core(&self, subject: &str) -> Result<CoreSubscription, MqError> {
        let subscriber = self
            .client
            .subscribe(subject.to_owned())
            .await
            .map_err(|err| MqError::Core(err.to_string()))?;
        self.client
            .flush()
            .await
            .map_err(|err| MqError::Connect(err.to_string()))?;
        Ok(CoreSubscription {
            client: self.client.clone(),
            subscriber,
        })
    }

    /// 创建或复用 run 队列的共享持久化 pull 消费者。
    pub async fn run_consumer(&self) -> Result<RunConsumer, MqError> {
        let js = jetstream::new(self.client.clone());
        let stream = js
            .get_or_create_stream(stream::Config {
                name: self.stream.clone(),
                subjects: vec![RUN_QUEUE_SUBJECT.to_owned()],
                retention: stream::RetentionPolicy::WorkQueue,
                storage: stream::StorageType::File,
                ..Default::default()
            })
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?;
        let consumer: async_nats::jetstream::consumer::PullConsumer = stream
            .get_or_create_consumer(
                RUN_QUEUE_CONSUMER,
                async_nats::jetstream::consumer::pull::Config {
                    durable_name: Some(RUN_QUEUE_CONSUMER.to_owned()),
                    ack_policy: async_nats::jetstream::consumer::AckPolicy::Explicit,
                    ack_wait: RUN_ACK_WAIT,
                    ..Default::default()
                },
            )
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?;
        Ok(RunConsumer { consumer })
    }
}

/// core NATS 消息：仅暴露主题与原始载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreMessage {
    subject: String,
    payload: Vec<u8>,
}

impl CoreMessage {
    /// 消息所属主题。
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// 消息载荷原始字节。
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

/// core NATS 订阅句柄：按到达顺序投递消息，取消订阅后停止投递。
pub struct CoreSubscription {
    client: Client,
    subscriber: async_nats::Subscriber,
}

impl CoreSubscription {
    /// 等待下一条消息；取消订阅或连接关闭后返回 `None`。
    pub async fn next(&mut self) -> Option<CoreMessage> {
        self.subscriber.next().await.map(|message| CoreMessage {
            subject: message.subject.to_string(),
            payload: message.payload.to_vec(),
        })
    }

    /// 取消订阅并刷新连接，确保服务端在返回前已停止向本订阅投递。
    pub async fn unsubscribe(&mut self) -> Result<(), MqError> {
        self.subscriber
            .unsubscribe()
            .await
            .map_err(|err| MqError::Core(err.to_string()))?;
        self.client
            .flush()
            .await
            .map_err(|err| MqError::Connect(err.to_string()))
    }
}

/// run 队列 pull 消费者句柄；同一 durable 消费者的克隆共享投递。
#[derive(Clone)]
pub struct RunConsumer {
    consumer: async_nats::jetstream::consumer::PullConsumer,
}

impl RunConsumer {
    /// 拉取至多 `max_messages` 条消息；无消息时最多等待 `wait` 后返回空列表。
    pub async fn fetch(
        &self,
        max_messages: usize,
        wait: Duration,
    ) -> Result<Vec<RunMessage>, MqError> {
        let mut stream = self
            .consumer
            .fetch()
            .max_messages(max_messages.max(1))
            .expires(wait)
            .messages()
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))?;
        let mut messages = Vec::new();
        while let Some(item) = stream.next().await {
            let message = item.map_err(|err| MqError::JetStream(err.to_string()))?;
            messages.push(RunMessage { inner: message });
        }
        Ok(messages)
    }
}

/// run 队列消息封装：隐藏底层消息类型，只暴露载荷与确认语义。
#[derive(Clone)]
pub struct RunMessage {
    inner: async_nats::jetstream::Message,
}

impl RunMessage {
    /// 消息载荷字节。
    pub fn payload(&self) -> &[u8] {
        self.inner.payload.as_ref()
    }

    /// 确认消息处理完成。
    pub async fn ack(&self) -> Result<(), MqError> {
        self.inner
            .ack()
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))
    }

    /// 处理中续期（延长 ack_wait）。
    pub async fn progress(&self) -> Result<(), MqError> {
        self.inner
            .ack_with(AckKind::Progress)
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))
    }

    /// 拒绝并延迟重投。
    pub async fn retry(&self, delay: Duration) -> Result<(), MqError> {
        self.inner
            .ack_with(AckKind::Nak(Some(delay)))
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))
    }

    /// 终止投递，不再重投（用于无法解析的坏消息）。
    pub async fn terminate(&self) -> Result<(), MqError> {
        self.inner
            .ack_with(AckKind::Term)
            .await
            .map_err(|err| MqError::JetStream(err.to_string()))
    }
}

/// 从连接串中拆出用户名密码，并返回去掉凭据的端点。
fn split_credentials(url: &str) -> (Option<(String, String)>, String) {
    let Ok(mut parsed) = Url::parse(url) else {
        return (None, url.to_owned());
    };
    let credentials = if parsed.username().is_empty() {
        None
    } else {
        Some((
            parsed.username().to_owned(),
            parsed.password().unwrap_or_default().to_owned(),
        ))
    };
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    (credentials, parsed.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use async_nats::jetstream::consumer;
    use futures::StreamExt;

    use super::*;

    #[test]
    fn splits_credentials_from_url() {
        let cases = [
            (
                "nats://lemon:lemon@127.0.0.1:4222",
                Some(("lemon", "lemon")),
                "nats://127.0.0.1:4222",
            ),
            ("nats://127.0.0.1:4222", None, "nats://127.0.0.1:4222"),
        ];

        for (input, expected_credentials, expected_endpoint) in cases {
            let (credentials, endpoint) = split_credentials(input);
            let credentials = credentials
                .as_ref()
                .map(|(user, password)| (user.as_str(), password.as_str()));
            assert_eq!(credentials, expected_credentials, "用例：{input}");
            assert!(
                endpoint.ends_with(expected_endpoint),
                "用例：{input}，实际端点：{endpoint}"
            );
            assert!(
                !endpoint.contains("lemon:lemon"),
                "端点不应保留凭据：{endpoint}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "需要本地 NATS"]
    async fn core_pub_sub_delivers_and_stops_after_unsubscribe() {
        let url = std::env::var("NATS_URL")
            .unwrap_or_else(|_| "nats://lemon:lemon@127.0.0.1:4222".to_owned());
        let nats = Nats::connect(&url, "LINGSENSE_TEST")
            .await
            .expect("连接 NATS 失败");
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间异常")
            .as_nanos();
        let subject = format!("lingsense.test.core.{suffix}");
        let mut subscription = nats.subscribe_core(&subject).await.expect("订阅失败");

        nats.publish_core(&subject, b"first")
            .await
            .expect("发布首条消息失败");
        let first = tokio::time::timeout(Duration::from_secs(2), subscription.next())
            .await
            .expect("等待首条消息超时")
            .expect("订阅已结束");
        assert_eq!(first.subject(), subject, "主题应一致");
        assert_eq!(first.payload(), b"first");

        subscription.unsubscribe().await.expect("取消订阅失败");
        nats.publish_core(&subject, b"second")
            .await
            .expect("发布第二条消息失败");
        let after = tokio::time::timeout(Duration::from_secs(1), subscription.next())
            .await
            .expect("取消订阅后应结束等待而不是继续收到消息");
        assert!(after.is_none(), "取消订阅后不应再收到消息");
    }

    #[tokio::test]
    #[ignore = "需要本地 NATS 与 JetStream"]
    async fn duplicate_nats_msg_id_is_deduplicated() {
        let url = std::env::var("NATS_URL")
            .unwrap_or_else(|_| "nats://lemon:lemon@127.0.0.1:4222".to_owned());
        let nats = Nats::connect(&url, "LINGSENSE_TEST")
            .await
            .expect("连接 NATS 失败");
        let js = jetstream::new(nats.client.clone());

        let subject = "test.dedupe";
        let _ = js.delete_stream("LINGSENSE_TEST").await;
        js.get_or_create_stream(stream::Config {
            name: "LINGSENSE_TEST".to_owned(),
            subjects: vec![subject.to_owned()],
            retention: stream::RetentionPolicy::WorkQueue,
            storage: stream::StorageType::Memory,
            ..Default::default()
        })
        .await
        .expect("创建测试流失败");

        let mut headers = async_nats::HeaderMap::new();
        headers.insert("Nats-Msg-Id", "dedupe-1");
        js.publish_with_headers(subject, headers.clone(), b"first".to_vec().into())
            .await
            .expect("发布第一条消息失败")
            .await
            .expect("第一条消息未被确认");
        js.publish_with_headers(subject, headers, b"second".to_vec().into())
            .await
            .expect("发布重复消息失败")
            .await
            .expect("重复消息未被确认");

        let consumer = js
            .create_consumer_on_stream(consumer::pull::Config::default(), "LINGSENSE_TEST")
            .await
            .expect("创建消费者失败");

        let mut batch = consumer
            .fetch()
            .max_messages(1)
            .expires(Duration::from_secs(2))
            .messages()
            .await
            .expect("拉取消息失败");
        let first = batch
            .next()
            .await
            .expect("应收到一条消息")
            .expect("读取消息失败");
        assert_eq!(first.payload.as_ref(), b"first".as_slice());
        first.ack().await.expect("确认消息失败");

        let mut rest = consumer
            .fetch()
            .max_messages(1)
            .expires(Duration::from_secs(1))
            .messages()
            .await
            .expect("第二次拉取失败");
        assert!(
            rest.next().await.is_none(),
            "同一 Nats-Msg-Id 的第二条消息不应进入流"
        );
    }
}
