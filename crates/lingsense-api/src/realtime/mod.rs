//! 实时网关：票据握手、连接注册表、订阅与游标续传、心跳限额与跨实例扇出。
//!
//! 握手路径 `/api/v1/ws` 自行校验一次性票据，不依赖可配置的登录免检白名单，
//! 也不受强制应用层加密路径约束；`POST /api/v1/ws/tickets` 仍走既有登录态、
//! 响应信封与可选的通信加密链路。

pub mod backend;
pub mod message;
pub mod origin;
pub mod outbound;
pub mod protocol;
pub mod subscription;
pub mod ticket;
pub mod topic;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequest, Request as AxumRequest, State};
use axum::http::header::{HOST, ORIGIN};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use futures::stream::SplitSink;
use futures::{SinkExt, StreamExt};
use lingsense_auth::{AuthError, AuthService, Principal, Subject};
use lingsense_core::error::{ErrorCode, ErrorEnvelope};
use lingsense_core::i18n::Locale;
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_mq::Nats;
use metrics::{counter, gauge};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::MissedTickBehavior;
use utoipa::ToSchema;

use self::backend::{BackendError, EventBackend, UserEventMessage};
use self::origin::OriginPolicy;
use self::outbound::{OutboundFrame, OutboundSender, PushError, channel as outbound_channel};
use self::protocol::{
    CLOSE_GOING_AWAY, CLOSE_NORMAL, CLOSE_POLICY_VIOLATION, CLOSE_REPLACED, CLOSE_SESSION_INVALID,
    CLOSE_SLOW_CONSUMER, ClientFrame, EventFrame, EventSignal, FrameError, ReplyFrame,
    SubscribeReply, parse_client_frame,
};
use self::subscription::{HeartbeatState, SubscriptionError, SubscriptionRegistry};
use self::ticket::{IssuedTicket, TicketError, TicketService, TicketStore};
use self::topic::{SYS_USER_TOPIC, Topic, TopicError, resolve_topic};
use crate::auth::{Authenticated, HasAuth, auth_error};
use crate::error::ApiError;
use crate::locale::RequestLocale;
use crate::request_id::RequestId;

pub use self::origin::validate_allowed_origins;

/// WebSocket 升级路径：自验证票据，不受白名单与强制加密配置影响。
pub const WS_PATH: &str = "/api/v1/ws";
/// 换取一次性连接票据的路径。
pub const WS_TICKET_PATH: &str = "/api/v1/ws/tickets";

/// 是否为实时升级路径（仅精确匹配，不含子路径）。
pub fn is_upgrade_path(path: &str) -> bool {
    path == WS_PATH
}

/// WebSocket 传输层允许的单帧硬上限，超过时由协议栈直接断开，避免先分配过大内存。
const WIRE_MAX_FRAME_BYTES: usize = 1024 * 1024;
/// WebSocket 传输层允许的单条消息硬上限。
const WIRE_MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// 网关限额，全部为内置默认值。
#[derive(Debug, Clone)]
pub struct RealtimeLimits {
    /// 单个客户端文本帧最大字节数。
    pub max_frame_bytes: usize,
    /// 每连接最大订阅数。
    pub max_subscriptions: usize,
    /// 发送队列最大帧数。
    pub max_queue_frames: usize,
    /// 发送队列最大字节数。
    pub max_queue_bytes: usize,
    /// 个人事件流最大保留条目数。
    pub stream_max_len: u64,
    /// 个人事件流滑动过期时间（秒）。
    pub stream_ttl_seconds: u64,
    /// 连接票据有效期（秒）。
    pub ticket_ttl_seconds: u64,
}

impl Default for RealtimeLimits {
    fn default() -> Self {
        Self {
            max_frame_bytes: 64 * 1024,
            max_subscriptions: 64,
            max_queue_frames: 256,
            max_queue_bytes: 1024 * 1024,
            stream_max_len: 512,
            stream_ttl_seconds: 30 * 60,
            ticket_ttl_seconds: ticket::DEFAULT_TICKET_TTL_SECONDS,
        }
    }
}

/// 网关时间参数。
#[derive(Debug, Clone)]
pub struct RealtimeTimings {
    /// 心跳 Ping 间隔。
    pub heartbeat_interval: Duration,
    /// 无 Pong 断开窗口。
    pub pong_timeout: Duration,
}

impl Default for RealtimeTimings {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(30),
            pong_timeout: Duration::from_secs(90),
        }
    }
}

/// 实时网关配置。
#[derive(Debug, Clone, Default)]
pub struct RealtimeOptions {
    /// 允许跨源建立连接的 Origin 白名单。
    pub allowed_origins: Vec<String>,
    /// 限额。
    pub limits: RealtimeLimits,
    /// 时间参数。
    pub timings: RealtimeTimings,
}

/// 当前 UTC 毫秒时间戳。
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 连接关闭通知；同一连接保留首次关闭原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CloseNotice {
    code: u16,
    reason: &'static str,
}

/// 仅当尚未记录关闭原因时写入，避免后续错误覆盖既有语义。
fn request_close_once(
    close_tx: &watch::Sender<Option<CloseNotice>>,
    code: u16,
    reason: &'static str,
) {
    let already_closed = {
        let current = close_tx.borrow();
        current.is_some()
    };
    if !already_closed {
        let _ = close_tx.send_replace(Some(CloseNotice { code, reason }));
    }
}

/// 每连接控制句柄：注册表与扇出方只通过它投递信号或请求关闭。
struct ConnectionHandle {
    connection_id: u64,
    session_id: SnowflakeId,
    user_id: SnowflakeId,
    signal_tx: mpsc::UnboundedSender<UserEventMessage>,
    close_tx: watch::Sender<Option<CloseNotice>>,
}

impl ConnectionHandle {
    /// 请求以指定关闭码断开连接。
    fn request_close(&self, code: u16, reason: &'static str) {
        request_close_once(&self.close_tx, code, reason);
    }
}

/// 每实例连接注册表：按会话唯一，并按用户建立扇出索引。
#[derive(Default)]
struct ConnectionRegistry {
    inner: Mutex<RegistryState>,
}

#[derive(Default)]
struct RegistryState {
    by_session: HashMap<SnowflakeId, Arc<ConnectionHandle>>,
    by_user: HashMap<SnowflakeId, HashSet<SnowflakeId>>,
}

impl ConnectionRegistry {
    fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 注册新连接并返回被顶替的旧连接（同一会话只保留最新一条）。
    fn register(&self, handle: Arc<ConnectionHandle>) -> Option<Arc<ConnectionHandle>> {
        let mut state = self.lock();
        let previous = state.by_session.insert(handle.session_id, handle.clone());
        state
            .by_user
            .entry(handle.user_id)
            .or_default()
            .insert(handle.session_id);
        previous
    }

    /// 注销连接；只有当前登记的同一连接实例才会被移除。
    fn unregister(&self, session_id: SnowflakeId, connection_id: u64) {
        let mut state = self.lock();
        let is_current = state
            .by_session
            .get(&session_id)
            .is_some_and(|handle| handle.connection_id == connection_id);
        if !is_current {
            return;
        }
        let Some(removed) = state.by_session.remove(&session_id) else {
            return;
        };
        let mut user_now_empty = None;
        if let Some(sessions) = state.by_user.get_mut(&removed.user_id) {
            sessions.remove(&session_id);
            if sessions.is_empty() {
                user_now_empty = Some(removed.user_id);
            }
        }
        if let Some(user_id) = user_now_empty {
            state.by_user.remove(&user_id);
        }
    }

    /// 本实例中属于指定用户的连接。
    fn handles_for_user(&self, user_id: SnowflakeId) -> Vec<Arc<ConnectionHandle>> {
        let state = self.lock();
        let Some(sessions) = state.by_user.get(&user_id) else {
            return Vec::new();
        };
        sessions
            .iter()
            .filter_map(|session_id| state.by_session.get(session_id).cloned())
            .collect()
    }

    /// 当前连接数量。
    fn len(&self) -> usize {
        self.lock().by_session.len()
    }
}

/// 实时网关：票据、连接注册表、事件读写与 NATS 扇出。
pub struct RealtimeGateway {
    auth: Arc<dyn AuthService>,
    ids: IdGenerator,
    options: RealtimeOptions,
    origins: OriginPolicy,
    tickets: TicketService,
    backend: Arc<dyn EventBackend>,
    registry: ConnectionRegistry,
    next_connection_id: AtomicU64,
}

impl HasAuth for RealtimeGateway {
    fn auth(&self) -> &Arc<dyn AuthService> {
        &self.auth
    }
}

impl RealtimeGateway {
    /// 由认证服务、ID 生成器、配置、票据存储与事件后端构造。
    pub fn new(
        auth: Arc<dyn AuthService>,
        ids: IdGenerator,
        options: RealtimeOptions,
        ticket_store: Arc<dyn TicketStore>,
        backend: Arc<dyn EventBackend>,
    ) -> Self {
        let origins = OriginPolicy::new(&options.allowed_origins);
        let tickets = TicketService::new(ticket_store, options.limits.ticket_ttl_seconds);
        Self {
            auth,
            ids,
            options,
            origins,
            tickets,
            backend,
            registry: ConnectionRegistry::new(),
            next_connection_id: AtomicU64::new(1),
        }
    }

    /// 当前配置。
    pub fn options(&self) -> &RealtimeOptions {
        &self.options
    }

    /// 票据服务。
    pub fn tickets(&self) -> &TicketService {
        &self.tickets
    }

    /// 本实例当前活跃连接数。
    pub fn local_connection_count(&self) -> usize {
        self.registry.len()
    }

    /// 为当前登录会话签发一次性连接票据。
    pub async fn issue_ticket(&self, principal: &Principal) -> Result<IssuedTicket, TicketError> {
        self.tickets.issue(principal, now_ms()).await
    }

    /// 向用户个人事件流写入事件并跨实例扇出，返回事件游标。
    ///
    /// 事件流写入失败向上返回；NATS 扇出失败只记录日志与指标，不改变已写入的事件流，
    /// 也不要求调用方回滚任何业务持久化状态。
    pub async fn emit_user_event(
        &self,
        user_id: SnowflakeId,
        event: &EventSignal,
    ) -> Result<String, BackendError> {
        let payload =
            serde_json::to_vec(event).map_err(|error| BackendError::Encode(error.to_string()))?;
        let cursor = match self
            .backend
            .append(
                user_id,
                &payload,
                self.options.limits.stream_max_len,
                self.options.limits.stream_ttl_seconds,
            )
            .await
        {
            Ok(cursor) => {
                counter!(
                    "lingsense_realtime_publish_total",
                    "stage" => "append",
                    "result" => "ok"
                )
                .increment(1);
                cursor
            }
            Err(error) => {
                counter!(
                    "lingsense_realtime_publish_total",
                    "stage" => "append",
                    "result" => "failed"
                )
                .increment(1);
                tracing::warn!(
                    error = %error,
                    user_id = %user_id,
                    event_type = %event.kind,
                    "realtime event stream append failed"
                );
                return Err(error);
            }
        };
        let message = UserEventMessage {
            cursor: cursor.clone(),
            event: event.clone(),
        };
        match self.backend.publish(user_id, &message).await {
            Ok(()) => {
                counter!(
                    "lingsense_realtime_publish_total",
                    "stage" => "fanout",
                    "result" => "ok"
                )
                .increment(1);
            }
            Err(error) => {
                counter!(
                    "lingsense_realtime_publish_total",
                    "stage" => "fanout",
                    "result" => "failed"
                )
                .increment(1);
                tracing::warn!(
                    error = %error,
                    user_id = %user_id,
                    cursor = %cursor,
                    event_type = %event.kind,
                    "realtime event fanout failed"
                );
            }
        }
        Ok(cursor)
    }

    /// 把跨实例投递的用户事件分发给本实例匹配连接；未订阅的连接在各自任务内丢弃。
    pub fn deliver_user_event(&self, user_id: SnowflakeId, message: UserEventMessage) {
        for handle in self.registry.handles_for_user(user_id) {
            let _ = handle.signal_tx.send(message.clone());
        }
    }

    /// 运行一条已升级的 WebSocket 连接，直至关闭并清理注册表。
    async fn run_connection(
        self: Arc<Self>,
        socket: WebSocket,
        principal: Principal,
        locale: Locale,
        handshake_request_id: String,
    ) {
        let Subject::User { id: user_id, .. } = principal.subject() else {
            tracing::warn!("realtime connection rejected: unsupported subject");
            return;
        };
        let user_id = *user_id;
        let session_id = principal.session_id();
        let connection_id = self.next_connection_id.fetch_add(1, Ordering::Relaxed);
        let (signal_tx, mut signal_rx) = mpsc::unbounded_channel::<UserEventMessage>();
        let (close_tx, mut close_rx) = watch::channel(None::<CloseNotice>);
        let handle = Arc::new(ConnectionHandle {
            connection_id,
            session_id,
            user_id,
            signal_tx,
            close_tx: close_tx.clone(),
        });
        if let Some(previous) = self.registry.register(handle.clone()) {
            tracing::info!(
                session_id = %session_id,
                user_id = %user_id,
                previous_connection = previous.connection_id,
                connection_id,
                "realtime connection replaced"
            );
            previous.request_close(CLOSE_REPLACED, "replaced");
        }
        gauge!("lingsense_realtime_connections").increment(1.0);
        tracing::info!(
            request_id = %handshake_request_id,
            connection_id,
            session_id = %session_id,
            user_id = %user_id,
            "realtime connection established"
        );

        let (sender, mut receiver) = socket.split();
        let (outbound_tx, mut outbound_rx) = outbound_channel(
            self.options.limits.max_queue_frames,
            self.options.limits.max_queue_bytes,
        );
        let writer_close_tx = close_tx.clone();
        let mut writer_close_rx = close_tx.subscribe();
        let writer_task = tokio::spawn(async move {
            let mut sink = sender;
            loop {
                let pending_close = { *writer_close_rx.borrow() };
                if let Some(notice) = pending_close {
                    send_close_frame(&mut sink, notice).await;
                    break;
                }
                tokio::select! {
                    biased;
                    changed = writer_close_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        let notice = { *writer_close_rx.borrow() };
                        if let Some(notice) = notice {
                            send_close_frame(&mut sink, notice).await;
                            break;
                        }
                    }
                    frame = outbound_rx.recv() => {
                        let Some(frame) = frame else {
                            break;
                        };
                        let message = match frame {
                            OutboundFrame::Text(text) => Message::Text(text.into()),
                            OutboundFrame::Ping(payload) => Message::Ping(payload.into()),
                        };
                        if let Err(error) = sink.send(message).await {
                            tracing::debug!(error = %error, connection_id, "realtime websocket write failed");
                            request_close_once(&writer_close_tx, CLOSE_GOING_AWAY, "transport_error");
                            break;
                        }
                    }
                }
            }
        });

        let mut subscriptions = SubscriptionRegistry::new(self.options.limits.max_subscriptions);
        let heartbeat_interval = self
            .options
            .timings
            .heartbeat_interval
            .max(Duration::from_millis(1));
        let pong_timeout = self
            .options
            .timings
            .pong_timeout
            .max(Duration::from_millis(1));
        let mut heartbeat = HeartbeatState::new(Instant::now(), pong_timeout);
        let mut ping_interval = tokio::time::interval_at(
            tokio::time::Instant::now() + heartbeat_interval,
            heartbeat_interval,
        );
        ping_interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let expiry = sleep_until_ms(principal.expires_at_ms());
        tokio::pin!(expiry);

        loop {
            tokio::select! {
                biased;
                changed = close_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    if close_rx.borrow().is_some() {
                        break;
                    }
                }
                _ = &mut expiry => {
                    request_close_once(&close_tx, CLOSE_SESSION_INVALID, "session_expired");
                    break;
                }
                _ = ping_interval.tick() => {
                    let now = Instant::now();
                    if heartbeat.is_expired(now) {
                        request_close_once(&close_tx, CLOSE_GOING_AWAY, "heartbeat_timeout");
                        break;
                    }
                    if enqueue_frame(&outbound_tx, OutboundFrame::Ping(Vec::new())).is_err() {
                        request_close_once(&close_tx, CLOSE_SLOW_CONSUMER, "slow_consumer");
                        break;
                    }
                }
                incoming = receiver.next() => {
                    let action = match incoming {
                        Some(Ok(Message::Text(text))) => {
                            if text.len() > self.options.limits.max_frame_bytes {
                                tracing::debug!(
                                    connection_id,
                                    len = text.len(),
                                    limit = self.options.limits.max_frame_bytes,
                                    "realtime frame exceeds size limit"
                                );
                                Some((CLOSE_POLICY_VIOLATION, "frame_too_large"))
                            } else {
                                self.handle_text(
                                    &text,
                                    &principal,
                                    &mut subscriptions,
                                    &outbound_tx,
                                    locale,
                                )
                                .await
                            }
                        }
                        Some(Ok(Message::Binary(_))) => {
                            tracing::debug!(connection_id, "realtime binary frame rejected");
                            Some((CLOSE_POLICY_VIOLATION, "binary_not_supported"))
                        }
                        // tungstenite 收到 Ping 会自动回复 Pong，这里无需额外转发。
                        Some(Ok(Message::Ping(_))) => None,
                        Some(Ok(Message::Pong(_))) => {
                            heartbeat.on_pong(Instant::now());
                            None
                        }
                        Some(Ok(Message::Close(_))) => Some((CLOSE_NORMAL, "client_closed")),
                        Some(Err(error)) => {
                            tracing::debug!(error = %error, connection_id, "realtime websocket read failed");
                            Some((CLOSE_GOING_AWAY, "transport_error"))
                        }
                        None => Some((CLOSE_NORMAL, "stream_closed")),
                    };
                    if let Some((code, reason)) = action {
                        request_close_once(&close_tx, code, reason);
                        break;
                    }
                }
                signal = signal_rx.recv() => {
                    let Some(first) = signal else {
                        break;
                    };
                    // 一次排空已就绪的积压信号：既保持顺序，也让慢消费者判定不被调度延迟掩盖。
                    let mut pending = Some(first);
                    let mut overflow = false;
                    while let Some(message) = pending.take().or_else(|| signal_rx.try_recv().ok()) {
                        if self
                            .process_user_event(&mut subscriptions, &outbound_tx, message)
                            .is_err()
                        {
                            overflow = true;
                            break;
                        }
                    }
                    if overflow {
                        request_close_once(&close_tx, CLOSE_SLOW_CONSUMER, "slow_consumer");
                        break;
                    }
                }
            }
        }

        let close_snapshot = { *close_tx.borrow() };
        if close_snapshot.is_none() {
            request_close_once(&close_tx, CLOSE_NORMAL, "normal");
        }
        let mut writer_task = writer_task;
        if tokio::time::timeout(Duration::from_secs(2), &mut writer_task)
            .await
            .is_err()
        {
            writer_task.abort();
        }
        self.registry.unregister(session_id, connection_id);
        gauge!("lingsense_realtime_connections").decrement(1.0);
        let notice = close_snapshot.unwrap_or(CloseNotice {
            code: CLOSE_NORMAL,
            reason: "normal",
        });
        counter!(
            "lingsense_realtime_disconnects_total",
            "code" => notice.code.to_string(),
            "reason" => notice.reason
        )
        .increment(1);
        tracing::info!(
            connection_id,
            session_id = %session_id,
            user_id = %user_id,
            code = notice.code,
            reason = notice.reason,
            "realtime connection closed"
        );
    }

    /// 处理一条客户端文本帧；返回关闭动作时连接以该关闭码退出。
    async fn handle_text(
        &self,
        text: &str,
        principal: &Principal,
        subscriptions: &mut SubscriptionRegistry,
        outbound: &OutboundSender,
        locale: Locale,
    ) -> Option<(u16, &'static str)> {
        let frame = match parse_client_frame(text) {
            Ok(frame) => frame,
            Err(FrameError::Fatal(reason)) => {
                tracing::debug!(reason, "realtime frame cannot be correlated; closing");
                return Some((CLOSE_POLICY_VIOLATION, reason));
            }
            Err(FrameError::Invalid { id, reason }) => {
                return self
                    .send_error_reply(
                        outbound,
                        &id,
                        ErrorCode::InvalidArguments,
                        locale,
                        Some(json!({ "reason": reason })),
                        None,
                    )
                    .err()
                    .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
            }
        };
        match frame {
            ClientFrame::Unsubscribe { id, topic } => {
                if !topic::valid_topic_syntax(&topic) {
                    return self
                        .send_error_reply(
                            outbound,
                            &id,
                            ErrorCode::InvalidArguments,
                            locale,
                            Some(json!({ "reason": "invalid_topic", "topic": topic })),
                            None,
                        )
                        .err()
                        .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
                }
                subscriptions.remove(&topic);
                self.send_reply_ok(outbound, &id, None)
                    .err()
                    .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"))
            }
            ClientFrame::Subscribe { id, topic, cursor } => {
                let resolved = match resolve_topic(&topic, principal) {
                    Ok(resolved) => resolved,
                    Err(TopicError::InvalidName) => {
                        return self
                            .send_error_reply(
                                outbound,
                                &id,
                                ErrorCode::InvalidArguments,
                                locale,
                                Some(json!({ "reason": "invalid_topic", "topic": topic })),
                                None,
                            )
                            .err()
                            .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
                    }
                    Err(TopicError::Unknown { topic }) => {
                        return self
                            .send_error_reply(
                                outbound,
                                &id,
                                ErrorCode::NotFound,
                                locale,
                                Some(json!({ "reason": "unknown_topic", "topic": topic })),
                                None,
                            )
                            .err()
                            .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
                    }
                    Err(TopicError::Forbidden { tool }) => {
                        return self
                            .send_error_reply(
                                outbound,
                                &id,
                                ErrorCode::Forbidden,
                                locale,
                                Some(json!({ "reason": "missing_tool", "tool": tool })),
                                None,
                            )
                            .err()
                            .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
                    }
                };
                if let Err(SubscriptionError::LimitReached) = subscriptions.reserve(&topic) {
                    let limit = self.options.limits.max_subscriptions;
                    return self
                        .send_error_reply(
                            outbound,
                            &id,
                            ErrorCode::QuotaExceeded,
                            locale,
                            Some(json!({ "reason": "subscription_limit", "limit": limit })),
                            Some(false),
                        )
                        .err()
                        .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"));
                }
                match resolved {
                    Topic::User => {
                        let Some(user_id) = principal_user_id(principal) else {
                            return Some((CLOSE_SESSION_INVALID, "session_invalid"));
                        };
                        self.handle_user_subscribe(
                            outbound,
                            &id,
                            &topic,
                            cursor,
                            user_id,
                            subscriptions,
                            locale,
                        )
                        .await
                    }
                    Topic::Platform { .. } | Topic::Script { .. } => {
                        if !subscriptions.contains(&topic) {
                            subscriptions.insert(&topic, cursor);
                        }
                        let current = subscriptions.last_cursor(&topic).map(str::to_owned);
                        let data = SubscribeReply {
                            topic: topic.clone(),
                            cursor: current,
                            window_expired: false,
                        };
                        self.send_subscribe_ok(outbound, &id, data)
                    }
                }
            }
        }
    }

    /// 处理个人主题 `sys.user` 的订阅：带游标时补发窗口内事件，超窗返回标志。
    #[allow(clippy::too_many_arguments)]
    async fn handle_user_subscribe(
        &self,
        outbound: &OutboundSender,
        id: &str,
        topic: &str,
        cursor: Option<String>,
        user_id: SnowflakeId,
        subscriptions: &mut SubscriptionRegistry,
        locale: Locale,
    ) -> Option<(u16, &'static str)> {
        let exists = subscriptions.contains(topic);
        let Some(cursor) = cursor else {
            let target = if exists {
                subscriptions.last_cursor(topic).map(str::to_owned)
            } else {
                match self.backend.last_cursor(user_id).await {
                    Ok(tip) => {
                        subscriptions.insert(topic, tip.clone());
                        tip
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            user_id = %user_id,
                            "failed to read realtime stream tip"
                        );
                        return self.reply_stream_unavailable(outbound, id, locale);
                    }
                }
            };
            let data = SubscribeReply {
                topic: topic.to_owned(),
                cursor: target,
                window_expired: false,
            };
            return self.send_subscribe_ok(outbound, id, data);
        };

        // 已有订阅时游标只前进不倒退，补发起点取两者中较晚者。
        let effective = subscriptions.merged_start(topic, &cursor);
        let count = usize::try_from(self.options.limits.stream_max_len)
            .unwrap_or(usize::MAX)
            .max(1);
        let read = match self
            .backend
            .read_after(user_id, Some(&effective), count)
            .await
        {
            Ok(read) => read,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    user_id = %user_id,
                    "failed to read realtime stream for resume"
                );
                return self.reply_stream_unavailable(outbound, id, locale);
            }
        };

        if read.window_expired {
            let tip = match self.backend.last_cursor(user_id).await {
                Ok(tip) => tip,
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        user_id = %user_id,
                        "failed to read realtime stream tip after window expiry"
                    );
                    return self.reply_stream_unavailable(outbound, id, locale);
                }
            };
            let reply_cursor = match tip {
                Some(tip) => {
                    subscriptions.insert(topic, Some(tip.clone()));
                    Some(tip)
                }
                None => {
                    if !subscriptions.contains(topic) {
                        subscriptions.insert(topic, None);
                    }
                    subscriptions.last_cursor(topic).map(str::to_owned)
                }
            };
            let data = SubscribeReply {
                topic: topic.to_owned(),
                cursor: reply_cursor,
                window_expired: true,
            };
            return self.send_subscribe_ok(outbound, id, data);
        }

        if !subscriptions.contains(topic) {
            subscriptions.insert(topic, Some(effective.clone()));
        } else if subscriptions.last_cursor(topic).is_none() {
            subscriptions.advance(topic, &effective);
        }
        let reply = SubscribeReply {
            topic: topic.to_owned(),
            cursor: Some(effective),
            window_expired: false,
        };
        if let Some(close) = self.send_subscribe_ok(outbound, id, reply) {
            return Some(close);
        }
        // 先回复成功，再按游标顺序补发；切换实时后的重叠事件由订阅表游标去重。
        for entry in read.entries {
            if !subscriptions.advance(topic, &entry.id) {
                continue;
            }
            match serde_json::from_slice::<EventSignal>(&entry.payload) {
                Ok(event) => {
                    let frame = EventFrame::new(topic, entry.id, event);
                    match serde_json::to_string(&frame) {
                        Ok(text) => {
                            if enqueue_frame(outbound, OutboundFrame::Text(text)).is_err() {
                                return Some((CLOSE_SLOW_CONSUMER, "slow_consumer"));
                            }
                        }
                        Err(error) => {
                            tracing::error!(error = %error, "failed to encode realtime event frame");
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        cursor = %entry.id,
                        "ignoring malformed realtime stream entry"
                    );
                }
            }
        }
        None
    }

    /// 按游标单调去重后把用户事件写入发送队列。
    fn process_user_event(
        &self,
        subscriptions: &mut SubscriptionRegistry,
        outbound: &OutboundSender,
        message: UserEventMessage,
    ) -> Result<(), PushError> {
        if !subscriptions.contains(SYS_USER_TOPIC) {
            return Ok(());
        }
        if !subscriptions.advance(SYS_USER_TOPIC, &message.cursor) {
            return Ok(());
        }
        let frame = EventFrame::new(SYS_USER_TOPIC, message.cursor, message.event);
        match serde_json::to_string(&frame) {
            Ok(text) => enqueue_frame(outbound, OutboundFrame::Text(text)),
            Err(error) => {
                tracing::error!(error = %error, "failed to encode realtime user event");
                Ok(())
            }
        }
    }

    fn send_reply_ok(
        &self,
        outbound: &OutboundSender,
        reply_to: &str,
        data: Option<Value>,
    ) -> Result<(), PushError> {
        let frame = ReplyFrame::ok(reply_to, data);
        match serde_json::to_string(&frame) {
            Ok(text) => enqueue_frame(outbound, OutboundFrame::Text(text)),
            Err(error) => {
                tracing::error!(error = %error, "failed to encode realtime reply");
                Ok(())
            }
        }
    }

    fn send_error_reply(
        &self,
        outbound: &OutboundSender,
        reply_to: &str,
        code: ErrorCode,
        locale: Locale,
        details: Option<Value>,
        retryable: Option<bool>,
    ) -> Result<(), PushError> {
        let request_id = self.ids.next_id().to_string();
        let mut envelope =
            ErrorEnvelope::new(code, locale.error_message(code), request_id.as_str());
        if let Some(details) = details {
            envelope = envelope.with_details(details);
        }
        if let Some(retryable) = retryable {
            envelope = envelope.with_retryable(retryable);
        }
        tracing::debug!(
            reply_to,
            request_id = %request_id,
            error_code = ?code,
            "realtime frame rejected"
        );
        let frame = ReplyFrame::error(reply_to, envelope);
        match serde_json::to_string(&frame) {
            Ok(text) => enqueue_frame(outbound, OutboundFrame::Text(text)),
            Err(error) => {
                tracing::error!(error = %error, "failed to encode realtime error reply");
                Ok(())
            }
        }
    }

    fn send_subscribe_ok(
        &self,
        outbound: &OutboundSender,
        reply_to: &str,
        data: SubscribeReply,
    ) -> Option<(u16, &'static str)> {
        let value = serde_json::to_value(data).ok();
        self.send_reply_ok(outbound, reply_to, value)
            .err()
            .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"))
    }

    fn reply_stream_unavailable(
        &self,
        outbound: &OutboundSender,
        reply_to: &str,
        locale: Locale,
    ) -> Option<(u16, &'static str)> {
        self.send_error_reply(
            outbound,
            reply_to,
            ErrorCode::Internal,
            locale,
            Some(json!({ "reason": "stream_unavailable" })),
            Some(true),
        )
        .err()
        .map(|_| (CLOSE_SLOW_CONSUMER, "slow_consumer"))
    }
}

/// 把服务端文本/Ping 帧入队；失败累加慢消费者指标。
fn enqueue_frame(outbound: &OutboundSender, frame: OutboundFrame) -> Result<(), PushError> {
    let result = outbound.try_push(frame);
    if result.is_err() {
        counter!("lingsense_realtime_slow_consumers_total").increment(1);
    }
    result
}

/// 发送关闭帧；发送失败只记调试日志，随后由任务退出关闭底层连接。
async fn send_close_frame(sink: &mut SplitSink<WebSocket, Message>, notice: CloseNotice) {
    let frame = CloseFrame {
        code: notice.code,
        reason: notice.reason.into(),
    };
    if let Err(error) = sink.send(Message::Close(Some(frame))).await {
        tracing::debug!(
            error = %error,
            code = notice.code,
            "failed to send realtime close frame"
        );
    }
}

/// 从主体提取用户 ID。
fn principal_user_id(principal: &Principal) -> Option<SnowflakeId> {
    match principal.subject() {
        Subject::User { id, .. } => Some(*id),
        _ => None,
    }
}

/// 等待到指定毫秒时间戳；超长等待分片执行，避免定时器溢出。
async fn sleep_until_ms(deadline_ms: i64) {
    const MAX_CHUNK: Duration = Duration::from_secs(24 * 60 * 60);
    loop {
        let remaining = deadline_ms.saturating_sub(now_ms());
        if remaining <= 0 {
            return;
        }
        let wait = Duration::from_millis(u64::try_from(remaining).unwrap_or(u64::MAX));
        tokio::time::sleep(wait.min(MAX_CHUNK)).await;
    }
}

/// 解析查询串中的单个参数。
fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    let query = query?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// 构造握手拒绝信封。
fn envelope_error(
    request_id: &RequestId,
    code: ErrorCode,
    locale: Locale,
    reason: &'static str,
) -> ApiError {
    ApiError::new(request_id, code, locale).with_details(json!({ "reason": reason }))
}

/// 启动 NATS core 订阅，把跨实例的用户事件投递给本实例匹配连接。
pub async fn spawn_fanout_listener(
    gateway: Arc<RealtimeGateway>,
    nats: Nats,
) -> Result<tokio::task::JoinHandle<()>, lingsense_mq::MqError> {
    let mut subscription = nats
        .subscribe_core(self::backend::USER_EVENT_SUBJECT_WILDCARD)
        .await?;
    let handle = tokio::spawn(async move {
        while let Some(message) = subscription.next().await {
            let Some(user_id) = self::backend::parse_user_event_subject(message.subject()) else {
                tracing::warn!(
                    subject = %message.subject(),
                    "ignoring realtime event with invalid subject"
                );
                continue;
            };
            match serde_json::from_slice::<UserEventMessage>(message.payload()) {
                Ok(event) => gateway.deliver_user_event(user_id, event),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        subject = %message.subject(),
                        "ignoring malformed realtime event"
                    );
                }
            }
        }
        tracing::warn!("realtime event subscription ended");
    });
    Ok(handle)
}

/// 实时通道路由：换票需要登录，升级路径自带票据校验。
pub fn router() -> Router<Arc<RealtimeGateway>> {
    Router::new()
        .route(WS_TICKET_PATH, post(issue_ticket))
        .route(WS_PATH, get(upgrade))
}

/// 换票响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WsTicketResponse {
    /// 一次性连接票据。
    pub ticket: String,
    /// 过期时间（毫秒时间戳）。
    pub expires_at: i64,
}

/// 用当前登录态换取一次性短时连接票据。
#[utoipa::path(
    post,
    path = "/api/v1/ws/tickets",
    tag = "realtime",
    responses((status = 200, description = "连接票据", body = WsTicketResponse))
)]
pub async fn issue_ticket(
    State(gateway): State<Arc<RealtimeGateway>>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<WsTicketResponse>, ApiError> {
    let issued = gateway
        .issue_ticket(&principal)
        .await
        .map_err(|error| ticket_error(&request_id, locale, error))?;
    Ok(Json(WsTicketResponse {
        ticket: issued.ticket,
        expires_at: issued.expires_at_ms,
    }))
}

/// 票据服务错误映射为统一错误信封。
fn ticket_error(request_id: &RequestId, locale: Locale, error: TicketError) -> ApiError {
    match error {
        TicketError::UnsupportedSubject => envelope_error(
            request_id,
            ErrorCode::Unauthorized,
            locale,
            "unsupported_subject",
        ),
        TicketError::Unavailable => {
            ApiError::new(request_id, ErrorCode::Internal, locale).with_retryable(true)
        }
    }
}

/// WebSocket 升级握手：校验 Origin 与一次性票据，复核会话后完成 101 升级。
pub async fn upgrade(
    State(gateway): State<Arc<RealtimeGateway>>,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    request: AxumRequest,
) -> Result<Response, ApiError> {
    let origin = request
        .headers()
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok());
    let host = request
        .headers()
        .get(HOST)
        .and_then(|value| value.to_str().ok());
    if !gateway.origins.allows(origin, host) {
        tracing::warn!(
            request_id = %request_id.0,
            origin = ?origin,
            host = ?host,
            "realtime upgrade rejected: origin not allowed"
        );
        return Err(envelope_error(
            &request_id,
            ErrorCode::Forbidden,
            locale,
            "origin_not_allowed",
        ));
    }
    let Some(ticket) =
        query_param(request.uri().query(), "ticket").filter(|value| !value.is_empty())
    else {
        return Err(envelope_error(
            &request_id,
            ErrorCode::Unauthorized,
            locale,
            "missing_ticket",
        ));
    };
    let record = match gateway.tickets.consume(&ticket, now_ms()).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            tracing::warn!(
                request_id = %request_id.0,
                "realtime upgrade rejected: invalid or expired ticket"
            );
            return Err(envelope_error(
                &request_id,
                ErrorCode::Unauthorized,
                locale,
                "invalid_ticket",
            ));
        }
        Err(error) => return Err(ticket_error(&request_id, locale, error)),
    };
    let principal = match gateway
        .auth
        .authenticate_session(&record.session_token_hash)
        .await
    {
        Ok(principal) => principal,
        Err(AuthError::Unavailable) => {
            return Err(auth_error(&request_id, locale, AuthError::Unavailable));
        }
        Err(error) => {
            tracing::warn!(
                request_id = %request_id.0,
                error = %error,
                "realtime upgrade rejected: session invalid"
            );
            return Err(envelope_error(
                &request_id,
                ErrorCode::Unauthorized,
                locale,
                "session_invalid",
            ));
        }
    };
    let subject_user = principal_user_id(&principal);
    let now = now_ms();
    if subject_user != Some(record.user_id)
        || principal.session_id() != record.session_id
        || principal.workspace_id() != record.workspace_id
        || principal.session_token_hash() != record.session_token_hash
        || principal.is_expired_at(now)
    {
        tracing::warn!(
            request_id = %request_id.0,
            "realtime upgrade rejected: ticket and session mismatch"
        );
        return Err(envelope_error(
            &request_id,
            ErrorCode::Unauthorized,
            locale,
            "session_invalid",
        ));
    }
    let ws = WebSocketUpgrade::from_request(request, &gateway)
        .await
        .map_err(|_| {
            envelope_error(
                &request_id,
                ErrorCode::InvalidArguments,
                locale,
                "upgrade_required",
            )
        })?
        .max_frame_size(WIRE_MAX_FRAME_BYTES)
        .max_message_size(WIRE_MAX_MESSAGE_BYTES);
    let connection_request_id = request_id.0.clone();
    Ok(ws.on_upgrade(move |socket| async move {
        gateway
            .run_connection(socket, principal, locale, connection_request_id)
            .await;
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limits_match_protocol_contract() {
        let options = RealtimeOptions::default();
        let limits = &options.limits;
        assert_eq!(limits.max_frame_bytes, 64 * 1024);
        assert_eq!(limits.max_subscriptions, 64);
        assert_eq!(limits.max_queue_frames, 256);
        assert_eq!(limits.max_queue_bytes, 1024 * 1024);
        assert_eq!(limits.stream_max_len, 512);
        assert_eq!(limits.stream_ttl_seconds, 30 * 60);
        assert_eq!(limits.ticket_ttl_seconds, 30);
        assert_eq!(options.timings.heartbeat_interval, Duration::from_secs(30));
        assert_eq!(options.timings.pong_timeout, Duration::from_secs(90));
        assert!(options.allowed_origins.is_empty());
    }

    #[test]
    fn matches_only_exact_upgrade_path() {
        assert!(is_upgrade_path("/api/v1/ws"));
        assert!(!is_upgrade_path("/api/v1/ws/"));
        assert!(!is_upgrade_path("/api/v1/ws/tickets"));
        assert!(!is_upgrade_path("/api/v1/ws/extra"));
    }

    #[test]
    fn parses_ticket_query_param() {
        assert_eq!(
            query_param(Some("ticket=abc-123"), "ticket").as_deref(),
            Some("abc-123")
        );
        assert_eq!(
            query_param(Some("foo=1&ticket=xyz&bar=2"), "ticket").as_deref(),
            Some("xyz")
        );
        assert_eq!(query_param(Some("foo=1"), "ticket"), None);
        assert_eq!(query_param(None, "ticket"), None);
    }

    #[test]
    fn registry_keeps_single_connection_per_session_and_indexes_users() {
        let registry = ConnectionRegistry::new();
        let make_handle = |connection_id: u64, session: i64, user: i64| {
            let (signal_tx, _signal_rx) = mpsc::unbounded_channel();
            let (close_tx, _close_rx) = watch::channel(None);
            Arc::new(ConnectionHandle {
                connection_id,
                session_id: SnowflakeId::from(session),
                user_id: SnowflakeId::from(user),
                signal_tx,
                close_tx,
            })
        };
        let first = make_handle(1, 10, 7);
        assert!(registry.register(first.clone()).is_none());
        let second = make_handle(2, 10, 7);
        let replaced = registry.register(second.clone()).expect("旧连接应被顶替");
        assert_eq!(replaced.connection_id, 1);
        assert_eq!(registry.len(), 1, "同一会话只保留一条连接");

        let other_user = make_handle(3, 11, 8);
        registry.register(other_user.clone());
        assert_eq!(registry.handles_for_user(SnowflakeId::from(7)).len(), 1);
        let user8 = registry.handles_for_user(SnowflakeId::from(8));
        assert_eq!(user8.len(), 1);
        assert_eq!(user8[0].connection_id, 3);

        // 旧连接退出时不得误删新连接。
        registry.unregister(SnowflakeId::from(10), 1);
        assert_eq!(registry.len(), 2);
        registry.unregister(SnowflakeId::from(10), 2);
        assert_eq!(registry.len(), 1);
        assert!(registry.handles_for_user(SnowflakeId::from(7)).is_empty());
        registry.unregister(SnowflakeId::from(11), 3);
        assert_eq!(registry.len(), 0);
        assert!(registry.handles_for_user(SnowflakeId::from(8)).is_empty());
    }

    #[test]
    fn close_notice_keeps_first_reason() {
        let (close_tx, close_rx) = watch::channel(None);
        request_close_once(&close_tx, CLOSE_REPLACED, "replaced");
        request_close_once(&close_tx, CLOSE_GOING_AWAY, "transport_error");
        assert_eq!(
            *close_rx.borrow(),
            Some(CloseNotice {
                code: CLOSE_REPLACED,
                reason: "replaced",
            })
        );
    }
}
