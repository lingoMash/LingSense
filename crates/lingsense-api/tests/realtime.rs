//! 实时网关：同构 Router 测试、真实监听端口 WebSocket 测试与本地依赖集成测试。
//!
//! 除标记 `#[ignore]` 的用例需要本地 PostgreSQL / Redis / NATS 外，其余用例使用内存
//! 票据存储与事件后端替身，但仍通过真实本地监听端口与手写 WebSocket 客户端验证升级、
//! 订阅、推送、续传、窗口过期、关闭码与限额。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use axum::http::{Request, StatusCode};
use axum::middleware;
use http_body_util::BodyExt;
use lingsense_api::crypto::{CryptoContext, LayerState};
use lingsense_api::envelope;
use lingsense_api::inbox::{InboxState, UnifiedSendService};
use lingsense_api::message::{
    MessageService, MessageState, RealtimeMessageNotifier, ScriptMessageSender,
};
use lingsense_api::notification::{
    NotificationService, NotificationState, RealtimeNotificationNotifier,
};
use lingsense_api::realtime::backend::{BackendError, EventBackend, UserEventMessage};
use lingsense_api::realtime::protocol::{EventSignal, parse_cursor};
use lingsense_api::realtime::ticket::{TicketRecord, TicketStore, ticket_storage_key};
use lingsense_api::realtime::{
    self, RealtimeGateway, RealtimeLimits, RealtimeOptions, RealtimeTimings, WS_PATH,
    WS_TICKET_PATH,
};
use lingsense_api::request_id;
use lingsense_api::request_log;
use lingsense_api::todo::{RealtimeTodoNotifier, TodoService, TodoState};
use lingsense_api::whitelist::{self, Gate, UrlWhitelist};
use lingsense_auth::{
    AuthError, AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, Principal, Subject, ToolCode, ToolCodeSet,
    UserVisibility,
};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_rhai::{
    InvocationChannel, ScriptCaller, ScriptDataScope, ScriptError, ScriptLimits, ScriptRuntime,
    ScriptRuntimeConfig,
};
use lingsense_store::{StreamEntry, StreamRead};
use serde_json::{Value, json};
use sqlx::Connection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tower::ServiceExt;

/// 与 crypto 测试共用的 SM2 私钥，确保完整中间件栈可启用通信加密。
const TEST_PRIVATE_KEY: &str = "3ddd2a3679bf6f1dfc3b49d3e99114718e48ec170eb4e4d3a82052dab19e8b50";

fn ids() -> IdGenerator {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn make_principal(
    user_id: SnowflakeId,
    session_id: SnowflakeId,
    token_hash: &str,
    tools: &[&str],
    expires_at_ms: i64,
) -> Principal {
    let permissions = tools
        .iter()
        .map(|tool| ToolCode::parse(*tool).expect("合法权限码"))
        .collect::<ToolCodeSet>();
    Principal::new(
        Subject::User {
            id: user_id,
            username: format!("rt-{user_id}"),
            nickname: "实时测试用户".to_owned(),
            email: None,
        },
        SnowflakeId::from(1),
        Vec::new(),
        Vec::new(),
        permissions,
        UserVisibility::all(),
        false,
        None,
        1,
        session_id,
        token_hash.to_owned(),
        expires_at_ms,
    )
}

/// 认证替身：令牌映射到主体，会话哈希映射到主体（供握手复核）。
struct StubAuth {
    tokens: Mutex<HashMap<String, Principal>>,
    sessions: Mutex<HashMap<String, Principal>>,
}

impl StubAuth {
    fn new(entries: Vec<(&str, Principal)>) -> Arc<Self> {
        let mut tokens = HashMap::new();
        let mut sessions = HashMap::new();
        for (token, principal) in entries {
            tokens.insert(token.to_owned(), principal.clone());
            sessions.insert(principal.session_token_hash().to_owned(), principal);
        }
        Arc::new(Self {
            tokens: Mutex::new(tokens),
            sessions: Mutex::new(sessions),
        })
    }

    fn revoke_session(&self, token_hash: &str) {
        self.sessions.lock().expect("锁未中毒").remove(token_hash);
    }
}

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
            Credential::Bearer(token) => self
                .tokens
                .lock()
                .expect("锁未中毒")
                .get(token)
                .cloned()
                .ok_or(AuthError::Unauthenticated),
            Credential::ApiKey(_) => Err(AuthError::Unauthenticated),
        }
    }

    async fn authenticate_session(&self, session_token_hash: &str) -> Result<Principal, AuthError> {
        let Some(principal) = self
            .sessions
            .lock()
            .expect("锁未中毒")
            .get(session_token_hash)
            .cloned()
        else {
            return Err(AuthError::SessionRevoked);
        };
        if principal.is_expired_at(now_ms()) {
            return Err(AuthError::SessionExpired);
        }
        Ok(principal)
    }

    async fn logout(&self, _principal: &Principal) -> Result<(), AuthError> {
        Ok(())
    }

    async fn logout_all(&self, _principal: &Principal) -> Result<u64, AuthError> {
        Ok(0)
    }

    async fn kick_out(
        &self,
        _actor: &Principal,
        _request: KickOutRequest,
    ) -> Result<u64, AuthError> {
        Ok(0)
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

/// 内存票据存储替身。
#[derive(Default)]
struct MemoryTicketStore {
    entries: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemoryTicketStore {
    fn seed_expired(&self, ticket: &str, record: &TicketRecord) {
        self.entries.lock().expect("锁未中毒").insert(
            ticket_storage_key(ticket),
            serde_json::to_vec(record).expect("序列化票据"),
        );
    }
}

#[async_trait]
impl TicketStore for MemoryTicketStore {
    async fn put_once(
        &self,
        key: &str,
        value: &[u8],
        _ttl_seconds: u64,
    ) -> Result<bool, lingsense_store::StoreError> {
        let mut entries = self.entries.lock().expect("锁未中毒");
        if entries.contains_key(key) {
            return Ok(false);
        }
        entries.insert(key.to_owned(), value.to_vec());
        Ok(true)
    }

    async fn take(&self, key: &str) -> Result<Option<Vec<u8>>, lingsense_store::StoreError> {
        Ok(self.entries.lock().expect("锁未中毒").remove(key))
    }
}

/// 内存事件流状态。
#[derive(Default)]
struct FakeStreamState {
    entries: Vec<StreamEntry>,
}

/// 内存事件后端替身：模拟长度裁剪、游标读取窗口与 NATS 发布记录。
#[derive(Default)]
struct FakeBackend {
    streams: Mutex<HashMap<SnowflakeId, FakeStreamState>>,
    published: Mutex<Vec<(SnowflakeId, UserEventMessage)>>,
    fail_publish: AtomicBool,
    counter: AtomicI64,
}

impl FakeBackend {
    fn next_cursor(&self) -> String {
        let sequence = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{sequence}-0")
    }

    fn drain_published(&self) -> Vec<(SnowflakeId, UserEventMessage)> {
        std::mem::take(&mut *self.published.lock().expect("锁未中毒"))
    }

    fn set_fail_publish(&self, fail: bool) {
        self.fail_publish.store(fail, Ordering::SeqCst);
    }
}

#[async_trait]
impl EventBackend for FakeBackend {
    async fn append(
        &self,
        user_id: SnowflakeId,
        payload: &[u8],
        max_len: u64,
        _ttl_seconds: u64,
    ) -> Result<String, BackendError> {
        let cursor = self.next_cursor();
        let mut streams = self.streams.lock().expect("锁未中毒");
        let stream = streams.entry(user_id).or_default();
        stream.entries.push(StreamEntry {
            id: cursor.clone(),
            payload: payload.to_vec(),
        });
        let max_len = usize::try_from(max_len).unwrap_or(usize::MAX).max(1);
        if stream.entries.len() > max_len {
            let excess = stream.entries.len() - max_len;
            stream.entries.drain(..excess);
        }
        Ok(cursor)
    }

    async fn last_cursor(&self, user_id: SnowflakeId) -> Result<Option<String>, BackendError> {
        let streams = self.streams.lock().expect("锁未中毒");
        Ok(streams
            .get(&user_id)
            .and_then(|stream| stream.entries.last())
            .map(|entry| entry.id.clone()))
    }

    async fn read_after(
        &self,
        user_id: SnowflakeId,
        cursor: Option<&str>,
        count: usize,
    ) -> Result<StreamRead, BackendError> {
        let streams = self.streams.lock().expect("锁未中毒");
        let entries = streams
            .get(&user_id)
            .map(|stream| stream.entries.clone())
            .unwrap_or_default();
        let cursor = cursor.filter(|value| !value.is_empty());
        let (start, window_expired) = match cursor {
            None | Some("0-0") => (None, false),
            Some(cursor) => {
                let Some(parsed) = parse_cursor(cursor) else {
                    return Ok(StreamRead {
                        entries: Vec::new(),
                        window_expired: true,
                    });
                };
                let Some(first) = entries.first().and_then(|entry| parse_cursor(&entry.id)) else {
                    return Ok(StreamRead {
                        entries: Vec::new(),
                        window_expired: true,
                    });
                };
                let last = entries
                    .last()
                    .and_then(|entry| parse_cursor(&entry.id))
                    .unwrap_or(first);
                (Some(parsed), parsed < first || parsed > last)
            }
        };
        let filtered = entries
            .into_iter()
            .filter(|entry| match start {
                Some(parsed) => parse_cursor(&entry.id).is_some_and(|id| id > parsed),
                None => true,
            })
            .take(count.max(1))
            .collect();
        Ok(StreamRead {
            entries: filtered,
            window_expired,
        })
    }

    async fn publish(
        &self,
        user_id: SnowflakeId,
        message: &UserEventMessage,
    ) -> Result<(), BackendError> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err(BackendError::Fanout("simulated fanout failure".to_owned()));
        }
        self.published
            .lock()
            .expect("锁未中毒")
            .push((user_id, message.clone()));
        Ok(())
    }
}

/// 与真实路由同构：实时路由 → 成功信封 → 登录闸门 → 请求日志 → 通信加密 → 请求标识。
fn full_router(gateway: Arc<RealtimeGateway>, auth: Arc<dyn AuthService>) -> Router {
    let gate = Gate::new(Arc::new(UrlWhitelist::new(["/api/v1/auth/login"])), auth);
    let crypto_layer = LayerState {
        context: Some(
            CryptoContext::from_private_hex(TEST_PRIVATE_KEY)
                .expect("测试私钥合法")
                .with_required_paths(vec![WS_PATH.to_owned()]),
        ),
        scripts: None,
    };
    Router::new()
        .merge(realtime::router().with_state(gateway))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(
            crypto_layer,
            lingsense_api::crypto::layer,
        ))
        .layer(middleware::from_fn_with_state(ids(), request_id::layer))
}

struct Harness {
    gateway: Arc<RealtimeGateway>,
    tickets: Arc<MemoryTicketStore>,
    backend: Arc<FakeBackend>,
    auth: Arc<StubAuth>,
    router: Router,
}

fn harness_stub(auth: Arc<StubAuth>, options: RealtimeOptions) -> Harness {
    let tickets = Arc::new(MemoryTicketStore::default());
    let backend = Arc::new(FakeBackend::default());
    let gateway = Arc::new(RealtimeGateway::new(
        auth.clone(),
        ids(),
        options,
        tickets.clone(),
        backend.clone(),
    ));
    let router = full_router(gateway.clone(), auth.clone());
    Harness {
        gateway,
        tickets,
        backend,
        auth,
        router,
    }
}

fn harness(entries: Vec<(&str, Principal)>) -> Harness {
    harness_stub(StubAuth::new(entries), RealtimeOptions::default())
}

async fn post_ticket(router: &Router, token: Option<&str>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method("POST").uri(WS_TICKET_PATH);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).expect("构造请求"))
        .await
        .expect("路由执行失败");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

async fn fetch_ticket(router: &Router, token: &str) -> String {
    let (status, body) = post_ticket(router, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "换票应成功：{body}");
    body["data"]["ticket"]
        .as_str()
        .expect("换票响应应含 ticket")
        .to_owned()
}

async fn spawn_server(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定测试端口失败");
    let addr = listener.local_addr().expect("读取测试端口失败");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    addr
}

/// 握手结果。
enum HandshakeOutcome {
    Upgraded(TestWsClient),
    Rejected { status: u16, body: Vec<u8> },
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

async fn ws_handshake(
    addr: SocketAddr,
    path_and_query: &str,
    origin: Option<&str>,
) -> Result<HandshakeOutcome, String> {
    let mut stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("连接失败: {error}"))?;
    let host_header = addr.to_string();
    let mut request = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
    );
    if let Some(origin) = origin {
        request.push_str(&format!("Origin: {origin}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| format!("写握手请求失败: {error}"))?;
    stream
        .flush()
        .await
        .map_err(|error| format!("刷握手请求失败: {error}"))?;

    let mut buffer = Vec::new();
    let header_end = loop {
        let mut chunk = [0u8; 4096];
        let read = timeout(Duration::from_secs(3), stream.read(&mut chunk))
            .await
            .map_err(|_| "读取握手响应超时".to_owned())?
            .map_err(|error| format!("读取握手响应失败: {error}"))?;
        if read == 0 {
            return Err("握手响应前连接已关闭".to_owned());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_subslice(&buffer, b"\r\n\r\n") {
            break position + 4;
        }
        if buffer.len() > 64 * 1024 {
            return Err("握手响应头过大".to_owned());
        }
    };
    let headers_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let status = headers_text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| format!("无法解析状态行: {headers_text}"))?;
    let leftover = buffer[header_end..].to_vec();
    if status == 101 {
        return Ok(HandshakeOutcome::Upgraded(TestWsClient {
            stream,
            buffer: leftover,
            auto_pong: false,
        }));
    }

    let content_length = headers_text.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            value.trim().parse::<usize>().ok()
        } else {
            None
        }
    });
    let mut body = leftover;
    if let Some(length) = content_length {
        while body.len() < length {
            let mut chunk = [0u8; 4096];
            let read = timeout(Duration::from_secs(3), stream.read(&mut chunk))
                .await
                .map_err(|_| "读取拒绝响应体超时".to_owned())?
                .map_err(|error| format!("读取拒绝响应体失败: {error}"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        body.truncate(length);
    }
    Ok(HandshakeOutcome::Rejected { status, body })
}

async fn connect_client(
    addr: SocketAddr,
    router: &Router,
    token: &str,
    origin: Option<String>,
) -> TestWsClient {
    let ticket = fetch_ticket(router, token).await;
    let path = format!("{WS_PATH}?ticket={ticket}");
    match ws_handshake(addr, &path, origin.as_deref())
        .await
        .expect("握手请求失败")
    {
        HandshakeOutcome::Upgraded(client) => client,
        HandshakeOutcome::Rejected { status, body } => panic!(
            "预期 101 升级，实际 {status}: {}",
            String::from_utf8_lossy(&body)
        ),
    }
}

/// 手写最小 WebSocket 客户端（RFC 6455 文本帧 + 掩码 + Ping/Pong/Close）。
struct TestWsClient {
    stream: TcpStream,
    buffer: Vec<u8>,
    auto_pong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WsFrame {
    opcode: u8,
    payload: Vec<u8>,
}

impl TestWsClient {
    fn enable_auto_pong(&mut self) {
        self.auto_pong = true;
    }

    async fn read_bytes(&mut self, count: usize, wait: Duration) -> Result<Vec<u8>, String> {
        let deadline = tokio::time::Instant::now() + wait;
        while self.buffer.len() < count {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err("timeout reading websocket frame".to_owned());
            }
            let mut chunk = [0u8; 4096];
            let read = timeout(remaining, self.stream.read(&mut chunk))
                .await
                .map_err(|_| "timeout reading websocket frame".to_owned())?
                .map_err(|error| format!("读取 WebSocket 数据失败: {error}"))?;
            if read == 0 {
                return Err("websocket connection closed".to_owned());
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
        Ok(self.buffer.drain(..count).collect())
    }

    async fn read_frame_raw(&mut self, wait: Duration) -> Result<WsFrame, String> {
        let header = self.read_bytes(2, wait).await?;
        let opcode = header[0] & 0x0f;
        let masked = header[1] & 0x80 != 0;
        let length_code = header[1] & 0x7f;
        let length = match length_code {
            126 => {
                let ext = self.read_bytes(2, wait).await?;
                usize::from(u16::from_be_bytes([ext[0], ext[1]]))
            }
            127 => {
                let ext = self.read_bytes(8, wait).await?;
                u64::from_be_bytes(ext.try_into().expect("8 字节长度")) as usize
            }
            other => usize::from(other),
        };
        let mask_key = if masked {
            Some(self.read_bytes(4, wait).await?)
        } else {
            None
        };
        let mut payload = self.read_bytes(length, wait).await?;
        if let Some(key) = mask_key {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= key[index % 4];
            }
        }
        Ok(WsFrame { opcode, payload })
    }

    async fn recv_frame(&mut self, wait: Duration) -> Result<WsFrame, String> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err("timeout reading websocket frame".to_owned());
            }
            let frame = self.read_frame_raw(remaining).await?;
            if frame.opcode == 0x9 {
                if self.auto_pong {
                    self.send_frame(0xA, &frame.payload).await?;
                    continue;
                }
                return Ok(frame);
            }
            if frame.opcode == 0xA {
                continue;
            }
            return Ok(frame);
        }
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let length = payload.len();
        if length < 126 {
            frame.push(0x80 | u8::try_from(length).expect("长度小于 126"));
        } else if length <= usize::from(u16::MAX) {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        frame.extend_from_slice(&mask);
        for (index, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[index % 4]);
        }
        self.stream
            .write_all(&frame)
            .await
            .map_err(|error| format!("写帧失败: {error}"))?;
        self.stream
            .flush()
            .await
            .map_err(|error| format!("刷新帧失败: {error}"))?;
        Ok(())
    }

    async fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes()).await
    }

    async fn send_json(&mut self, value: &Value) -> Result<(), String> {
        self.send_text(&value.to_string()).await
    }

    async fn recv_text(&mut self, wait: Duration) -> Result<Value, String> {
        let frame = self.recv_frame(wait).await?;
        if frame.opcode == 0x8 {
            return Err(format!(
                "连接已关闭：{:?}",
                frame
                    .payload
                    .get(..2)
                    .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
            ));
        }
        if frame.opcode != 0x1 {
            return Err(format!("预期文本帧，实际 opcode={}", frame.opcode));
        }
        serde_json::from_slice(&frame.payload)
            .map_err(|error| format!("文本帧不是合法 JSON: {error}"))
    }

    async fn recv_close(&mut self, wait: Duration) -> Result<(u16, String), String> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err("等待关闭帧超时".to_owned());
            }
            let frame = self.recv_frame(remaining).await?;
            if frame.opcode != 0x8 {
                continue;
            }
            if frame.payload.len() < 2 {
                return Err("关闭帧缺少关闭码".to_owned());
            }
            let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
            let reason = String::from_utf8_lossy(&frame.payload[2..]).into_owned();
            return Ok((code, reason));
        }
    }

    /// 持续读取并自动回复心跳，保持连接活跃指定时长。
    async fn pump_for(&mut self, total: Duration) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + total;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            let step = remaining.min(Duration::from_millis(20));
            match self.recv_frame(step).await {
                Ok(_) => {}
                Err(error) if error.contains("timeout") => {}
                Err(error) => return Err(error),
            }
        }
    }

    async fn expect_no_frame(&mut self, wait: Duration) {
        match self.recv_frame(wait).await {
            Err(error) if error.contains("timeout") => {}
            Ok(frame) => panic!("不应收到帧：{frame:?}"),
            Err(error) => panic!("预期静默等待，实际连接异常：{error}"),
        }
    }
}

async fn subscribe(
    client: &mut TestWsClient,
    id: &str,
    topic: &str,
    cursor: Option<&str>,
) -> Value {
    let mut frame = json!({
        "v": 1,
        "type": "subscribe",
        "id": id,
        "topic": topic,
    });
    if let Some(cursor) = cursor {
        frame["cursor"] = json!(cursor);
    }
    client.send_json(&frame).await.expect("发送订阅帧失败");
    client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("读取订阅回复失败")
}

async fn unsubscribe(client: &mut TestWsClient, id: &str, topic: &str) -> Value {
    let frame = json!({
        "v": 1,
        "type": "unsubscribe",
        "id": id,
        "topic": topic,
    });
    client.send_json(&frame).await.expect("发送取消订阅帧失败");
    client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("读取取消订阅回复失败")
}

/// 写入事件流并把扇出消息直接投递给本地连接（模拟 NATS 扇出）。
async fn emit_and_deliver(
    gateway: &Arc<RealtimeGateway>,
    backend: &FakeBackend,
    user_id: SnowflakeId,
    event: &EventSignal,
) -> String {
    let cursor = gateway
        .emit_user_event(user_id, event)
        .await
        .expect("写入事件流失败");
    for (target, message) in backend.drain_published() {
        gateway.deliver_user_event(target, message);
    }
    cursor
}

async fn wait_until<F: Fn() -> bool>(condition: F, wait: Duration, label: &str) {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        if condition() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("等待超时：{label}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn ticket_endpoint_requires_login_and_upgrade_is_self_validated() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let env = harness(vec![("token-a", principal)]);

    // 未携带令牌：鉴权闸门拒绝，返回统一错误信封。
    let (status, body) = post_ticket(&env.router, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");
    assert_eq!(body["code"], 401);

    let (status, body) = post_ticket(&env.router, Some("bad-token")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error_code"], "unauthorized");

    // 携带有效令牌：成功信封包装票据与毫秒过期时间。
    let before = now_ms();
    let (status, body) = post_ticket(&env.router, Some("token-a")).await;
    let after = now_ms();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["code"], 200);
    assert!(body["requestId"].as_str().is_some_and(|id| !id.is_empty()));
    let ticket = body["data"]["ticket"].as_str().expect("应返回票据");
    assert_eq!(ticket.len(), 43, "32 字节随机票据应为 43 个 base64url 字符");
    let expires_at = body["data"]["expiresAt"].as_i64().expect("应返回过期时间");
    assert!(
        expires_at >= before + 30_000 && expires_at <= after + 30_000,
        "过期时间应在 30 秒有效期区间：{expires_at}"
    );

    // 升级路径不经 Bearer 闸门，也不被强制加密路径拦截：直接进入 Origin 校验。
    let response = env
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(WS_PATH)
                .header(HOST, "localhost:8088")
                .header(ORIGIN, "https://evil.example")
                .body(Body::empty())
                .expect("构造请求"),
        )
        .await
        .expect("路由执行失败");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("错误信封 JSON");
    assert_eq!(json["error_code"], "forbidden");
    assert_eq!(json["details"]["reason"], "origin_not_allowed");

    // 缺失 Origin 且未带票据：放行到网关后返回缺少票据。
    let response = env
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(WS_PATH)
                .header(HOST, "localhost:8088")
                .body(Body::empty())
                .expect("构造请求"),
        )
        .await
        .expect("路由执行失败");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("错误信封 JSON");
    assert_eq!(json["error_code"], "unauthorized");
    assert_eq!(json["details"]["reason"], "missing_ticket");

    // 同源 Origin 通过校验；没有升级头时返回 upgrade_required 而非 401/403。
    let response = env
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("{WS_PATH}?ticket={ticket}"))
                .header(HOST, "localhost:8088")
                .header(ORIGIN, "http://localhost:8088")
                .body(Body::empty())
                .expect("构造请求"),
        )
        .await
        .expect("路由执行失败");
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("错误信封 JSON");
    assert_eq!(json["error_code"], "invalid_arguments");
    assert_eq!(json["details"]["reason"], "upgrade_required");

    // 配置白名单 Origin：跨源请求通过 Origin 校验（随后因缺票据返回 401）。
    let options = RealtimeOptions {
        allowed_origins: vec!["https://admin.example.com".to_owned()],
        ..Default::default()
    };
    let env_allowed = harness_stub(env.auth.clone(), options);
    let response = env_allowed
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(WS_PATH)
                .header(HOST, "api.example.com")
                .header(ORIGIN, "https://admin.example.com")
                .body(Body::empty())
                .expect("构造请求"),
        )
        .await
        .expect("路由执行失败");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("错误信封 JSON");
    assert_eq!(json["details"]["reason"], "missing_ticket");
}

#[tokio::test]
async fn upgrade_rejects_forged_reused_expired_and_revoked_session_tickets() {
    let user_a = ids().next_id();
    let session_a = ids().next_id();
    let principal_a = make_principal(user_a, session_a, "hash-a", &[], i64::MAX);
    let user_b = ids().next_id();
    let session_b = ids().next_id();
    let principal_b = make_principal(user_b, session_b, "hash-b", &[], i64::MAX);
    let env = harness(vec![
        ("token-a", principal_a),
        ("token-b", principal_b.clone()),
    ]);
    let addr = spawn_server(env.router.clone()).await;

    // 缺少票据。
    match ws_handshake(addr, WS_PATH, None).await.expect("握手请求") {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 401);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["error_code"], "unauthorized");
            assert_eq!(json["details"]["reason"], "missing_ticket");
        }
        HandshakeOutcome::Upgraded(_) => panic!("缺少票据不应升级"),
    }

    // 伪造票据。
    match ws_handshake(addr, &format!("{WS_PATH}?ticket=forged-ticket"), None)
        .await
        .expect("握手请求")
    {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 401);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["details"]["reason"], "invalid_ticket");
        }
        HandshakeOutcome::Upgraded(_) => panic!("伪造票据不应升级"),
    }

    // 跨源 Origin 在消费票据之前拒绝；同一票据随后仍可用于同源升级。
    let ticket = fetch_ticket(&env.router, "token-a").await;
    match ws_handshake(
        addr,
        &format!("{WS_PATH}?ticket={ticket}"),
        Some("https://evil.example"),
    )
    .await
    .expect("握手请求")
    {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 403);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["error_code"], "forbidden");
            assert_eq!(json["details"]["reason"], "origin_not_allowed");
        }
        HandshakeOutcome::Upgraded(_) => panic!("跨源请求不应升级"),
    }
    let same_origin = format!("http://{addr}");
    let upgraded = match ws_handshake(
        addr,
        &format!("{WS_PATH}?ticket={ticket}"),
        Some(&same_origin),
    )
    .await
    .expect("握手请求")
    {
        HandshakeOutcome::Upgraded(client) => client,
        HandshakeOutcome::Rejected { status, body } => panic!(
            "同源请求应升级，实际 {status}: {}",
            String::from_utf8_lossy(&body)
        ),
    };
    drop(upgraded);

    // 票据只能消费一次。
    match ws_handshake(addr, &format!("{WS_PATH}?ticket={ticket}"), None)
        .await
        .expect("握手请求")
    {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 401);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["details"]["reason"], "invalid_ticket");
        }
        HandshakeOutcome::Upgraded(_) => panic!("重复使用票据不应升级"),
    }

    // 已过期票据：即使仍存在于存储中也拒绝。
    let expired = TicketRecord {
        workspace_id: SnowflakeId::from(1),
        user_id: user_a,
        session_id: session_a,
        session_token_hash: "hash-a".to_owned(),
        expires_at_ms: now_ms() - 1_000,
    };
    env.tickets.seed_expired("expired-ticket", &expired);
    match ws_handshake(addr, &format!("{WS_PATH}?ticket=expired-ticket"), None)
        .await
        .expect("握手请求")
    {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 401);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["details"]["reason"], "invalid_ticket");
        }
        HandshakeOutcome::Upgraded(_) => panic!("过期票据不应升级"),
    }

    // 对应会话在换票后被撤销：握手复核失败。
    let ticket_b = fetch_ticket(&env.router, "token-b").await;
    env.auth.revoke_session(principal_b.session_token_hash());
    match ws_handshake(addr, &format!("{WS_PATH}?ticket={ticket_b}"), None)
        .await
        .expect("握手请求")
    {
        HandshakeOutcome::Rejected { status, body } => {
            assert_eq!(status, 401);
            let json: Value = serde_json::from_slice(&body).expect("错误信封");
            assert_eq!(json["details"]["reason"], "session_invalid");
        }
        HandshakeOutcome::Upgraded(_) => panic!("失效会话不应升级"),
    }
}

#[tokio::test]
async fn upgrade_subscribes_personal_topic_and_delivers_only_own_events() {
    let user_a = ids().next_id();
    let session_a = ids().next_id();
    let principal_a = make_principal(user_a, session_a, "hash-a", &[], i64::MAX);
    let user_b = ids().next_id();
    let session_b = ids().next_id();
    let principal_b = make_principal(user_b, session_b, "hash-b", &[], i64::MAX);
    let env = harness(vec![("token-a", principal_a), ("token-b", principal_b)]);
    let addr = spawn_server(env.router.clone()).await;

    // 缺失 Origin 仍可凭有效票据升级；带同源 Origin 也可升级。
    let mut client_a = connect_client(addr, &env.router, "token-a", None).await;
    let mut client_b =
        connect_client(addr, &env.router, "token-b", Some(format!("http://{addr}"))).await;

    let reply_a = subscribe(&mut client_a, "sub-a", "sys.user", None).await;
    assert_eq!(reply_a["v"], 1);
    assert_eq!(reply_a["type"], "reply");
    assert_eq!(reply_a["replyTo"], "sub-a");
    assert_eq!(reply_a["ok"], true);
    assert_eq!(reply_a["data"]["topic"], "sys.user");
    assert!(reply_a["data"]["cursor"].is_null());
    assert_eq!(reply_a["data"]["windowExpired"], false);
    let reply_b = subscribe(&mut client_b, "sub-b", "sys.user", None).await;
    assert_eq!(reply_b["ok"], true);

    assert_eq!(env.gateway.local_connection_count(), 2);

    // 发给 A 的事件信号只到达 A，B 不收到。
    let signal_1 =
        EventSignal::new("notify.created", 1_734_652_800_000).with_resource("notification", "n-1");
    let cursor_1 = emit_and_deliver(&env.gateway, &env.backend, user_a, &signal_1).await;
    let frame_a = client_a
        .recv_text(Duration::from_secs(2))
        .await
        .expect("A 应收到事件");
    assert_eq!(frame_a["v"], 1);
    assert_eq!(frame_a["type"], "event");
    assert_eq!(frame_a["topic"], "sys.user");
    assert_eq!(frame_a["cursor"], cursor_1);
    assert_eq!(frame_a["event"]["type"], "notify.created");
    assert_eq!(frame_a["event"]["ts"], 1_734_652_800_000_i64);
    assert_eq!(frame_a["event"]["resource"]["kind"], "notification");
    assert_eq!(frame_a["event"]["resource"]["id"], "n-1");
    assert!(
        frame_a["event"].get("body").is_none(),
        "事件信号只含类型、时间与资源引用"
    );
    client_b.expect_no_frame(Duration::from_millis(200)).await;

    // 第二条事件游标严格单调递增。
    let signal_2 =
        EventSignal::new("notify.created", 1_734_652_800_001).with_resource("notification", "n-2");
    let cursor_2 = emit_and_deliver(&env.gateway, &env.backend, user_a, &signal_2).await;
    let frame_a2 = client_a
        .recv_text(Duration::from_secs(2))
        .await
        .expect("A 应收到第二条事件");
    assert_eq!(frame_a2["cursor"], cursor_2);
    assert!(
        parse_cursor(&cursor_2) > parse_cursor(&cursor_1),
        "游标应单调递增：{cursor_1} -> {cursor_2}"
    );

    // 发给 B 的事件只到达 B。
    let signal_b = EventSignal::new("notify.created", 1_734_652_800_002);
    let cursor_b = emit_and_deliver(&env.gateway, &env.backend, user_b, &signal_b).await;
    let frame_b = client_b
        .recv_text(Duration::from_secs(2))
        .await
        .expect("B 应收到自己的事件");
    assert_eq!(frame_b["cursor"], cursor_b);
    client_a.expect_no_frame(Duration::from_millis(200)).await;

    // 取消订阅后不再收到事件。
    let reply = unsubscribe(&mut client_a, "un-a", "sys.user").await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["replyTo"], "un-a");
    let _ = emit_and_deliver(
        &env.gateway,
        &env.backend,
        user_a,
        &EventSignal::new("notify.created", 1_734_652_800_003),
    )
    .await;
    client_a.expect_no_frame(Duration::from_millis(200)).await;

    // 未注册平台主题返回统一错误信封。
    let error = subscribe(&mut client_a, "bad-topic", "notify.created", None).await;
    assert_eq!(error["type"], "reply");
    assert_eq!(error["replyTo"], "bad-topic");
    assert_eq!(error["ok"], false);
    assert!(error.get("data").is_none());
    let envelope = &error["error"];
    assert_eq!(envelope["code"], 404);
    assert_eq!(envelope["error_code"], "not_found");
    assert!(envelope["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert!(
        envelope["requestId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert_eq!(envelope["retryable"], false);
    assert_eq!(envelope["details"]["reason"], "unknown_topic");

    // 参数错误（版本不受支持）同样返回统一错误信封且保留关联 ID。
    client_a
        .send_json(&json!({
            "v": 2,
            "type": "subscribe",
            "id": "bad-version",
            "topic": "sys.user"
        }))
        .await
        .expect("发送非法版本帧");
    let error = client_a
        .recv_text(Duration::from_secs(2))
        .await
        .expect("应返回错误回复");
    assert_eq!(error["ok"], false);
    assert_eq!(error["error"]["code"], 400);
    assert_eq!(error["error"]["error_code"], "invalid_arguments");
    assert_eq!(error["error"]["details"]["reason"], "unsupported_version");
}

#[tokio::test]
async fn cursor_resume_backfills_in_order_and_dedupes_live_events() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let env = harness(vec![("token-a", principal)]);
    let addr = spawn_server(env.router.clone()).await;

    // 离线期间写入三条事件。
    let cursor_1 = env
        .gateway
        .emit_user_event(user, &EventSignal::new("notify.created", 1))
        .await
        .expect("写入事件 1");
    let cursor_2 = env
        .gateway
        .emit_user_event(user, &EventSignal::new("notify.created", 2))
        .await
        .expect("写入事件 2");
    let cursor_3 = env
        .gateway
        .emit_user_event(user, &EventSignal::new("notify.created", 3))
        .await
        .expect("写入事件 3");
    env.backend.drain_published();

    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "resume", "sys.user", Some(&cursor_1)).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["replyTo"], "resume");
    assert_eq!(reply["data"]["topic"], "sys.user");
    assert_eq!(reply["data"]["cursor"], cursor_1);
    assert_eq!(reply["data"]["windowExpired"], false);

    // 先收到补发的两条事件，按游标升序且内容完整。
    let backfill_1 = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("补发事件 1");
    let backfill_2 = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("补发事件 2");
    assert_eq!(backfill_1["cursor"], cursor_2);
    assert_eq!(backfill_1["event"]["ts"], 2);
    assert_eq!(backfill_2["cursor"], cursor_3);
    assert_eq!(backfill_2["event"]["ts"], 3);

    // 切换到实时后，新事件继续投递。
    let signal_4 = EventSignal::new("notify.created", 4);
    let cursor_4 = emit_and_deliver(&env.gateway, &env.backend, user, &signal_4).await;
    let live = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("实时事件 4");
    assert_eq!(live["cursor"], cursor_4);
    assert_eq!(live["event"]["ts"], 4);

    // 模拟扇出重复/乱序投递：已投递游标不再重复发送。
    env.gateway.deliver_user_event(
        user,
        UserEventMessage {
            cursor: cursor_3.clone(),
            event: EventSignal::new("notify.created", 3),
        },
    );
    env.gateway.deliver_user_event(
        user,
        UserEventMessage {
            cursor: cursor_4.clone(),
            event: signal_4.clone(),
        },
    );
    client.expect_no_frame(Duration::from_millis(250)).await;

    // 后续实时事件不丢。
    let signal_5 = EventSignal::new("notify.created", 5);
    let cursor_5 = emit_and_deliver(&env.gateway, &env.backend, user, &signal_5).await;
    let live_5 = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("实时事件 5");
    assert_eq!(live_5["cursor"], cursor_5);
    assert_eq!(live_5["event"]["ts"], 5);
    drop(client);

    // 不带游标订阅：从当前末尾开始，只接收之后的新事件。
    wait_until(
        || env.gateway.local_connection_count() == 0,
        Duration::from_secs(2),
        "旧连接注销",
    )
    .await;
    let mut fresh = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut fresh, "now", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["cursor"], cursor_5);
    assert_eq!(reply["data"]["windowExpired"], false);

    let signal_6 = EventSignal::new("notify.created", 6);
    let cursor_6 = emit_and_deliver(&env.gateway, &env.backend, user, &signal_6).await;
    let live_6 = fresh
        .recv_text(Duration::from_secs(2))
        .await
        .expect("实时事件 6");
    assert_eq!(live_6["cursor"], cursor_6);
    assert_eq!(live_6["event"]["ts"], 6);
}

#[tokio::test]
async fn cursor_outside_window_or_invalid_marks_window_expired() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let options = RealtimeOptions {
        limits: RealtimeLimits {
            stream_max_len: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let env = harness_stub(StubAuth::new(vec![("token-a", principal)]), options);
    let addr = spawn_server(env.router.clone()).await;

    let mut cursors = Vec::new();
    for index in 0..5 {
        let cursor = env
            .gateway
            .emit_user_event(user, &EventSignal::new("notify.created", index))
            .await
            .expect("写入事件");
        cursors.push(cursor);
    }
    env.backend.drain_published();
    let last = &cursors[4];

    // 游标早于保留窗口：返回 windowExpired，并以当前末尾作为后续实时起点。
    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "old", "sys.user", Some(&cursors[0])).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], true);
    assert_eq!(reply["data"]["cursor"], *last);
    client.expect_no_frame(Duration::from_millis(250)).await;

    // 窗口过期后订阅仍可接收实时事件。
    let signal = EventSignal::new("notify.created", 100);
    let live_cursor = emit_and_deliver(&env.gateway, &env.backend, user, &signal).await;
    let live = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("窗口过期后仍应接收实时事件");
    assert_eq!(live["cursor"], live_cursor);
    drop(client);

    // 仍在新窗口内的游标可以正常续传（仅补发其后条目）。
    wait_until(
        || env.gateway.local_connection_count() == 0,
        Duration::from_secs(2),
        "旧连接注销",
    )
    .await;
    // 此时流窗口保留 cursors[3]（4-0）、cursors[4]（5-0）与 live_cursor（6-0）。
    let edge_cursor = &cursors[3];
    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "edge", "sys.user", Some(edge_cursor)).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    assert_eq!(reply["data"]["cursor"], *edge_cursor);
    let mut received = Vec::new();
    for _ in 0..2 {
        let frame = client
            .recv_text(Duration::from_secs(2))
            .await
            .expect("窗口边界续传");
        received.push(frame["cursor"].as_str().expect("游标字符串").to_owned());
    }
    assert_eq!(
        received,
        vec![cursors[4].clone(), live_cursor.clone()],
        "窗口内游标应补齐其后全部保留条目"
    );
    drop(client);

    // 无法识别的游标：返回 windowExpired，并给出当前末尾游标。
    wait_until(
        || env.gateway.local_connection_count() == 0,
        Duration::from_secs(2),
        "旧连接注销",
    )
    .await;
    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "invalid", "sys.user", Some("not-a-cursor")).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], true);
    assert_eq!(reply["data"]["cursor"], live_cursor);
}

#[tokio::test]
async fn new_connection_for_same_session_replaces_old_with_4001() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let env = harness(vec![("token-a", principal)]);
    let addr = spawn_server(env.router.clone()).await;

    let mut first = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut first, "first", "sys.user", None).await;
    assert_eq!(reply["ok"], true);

    let mut second = connect_client(addr, &env.router, "token-a", None).await;
    let (code, reason) = first
        .recv_close(Duration::from_secs(2))
        .await
        .expect("旧连接应收到关闭帧");
    assert_eq!(code, 4001);
    assert_eq!(reason, "replaced");

    let reply = subscribe(&mut second, "second", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    wait_until(
        || env.gateway.local_connection_count() == 1,
        Duration::from_secs(2),
        "旧连接清理后仅保留一条连接",
    )
    .await;
}

#[tokio::test]
async fn session_expiry_closes_connection_with_4002() {
    let user = ids().next_id();
    let session = ids().next_id();
    let expires_at_ms = now_ms() + 800;
    let principal = make_principal(user, session, "hash-a", &[], expires_at_ms);
    let env = harness(vec![("token-a", principal)]);
    let addr = spawn_server(env.router.clone()).await;

    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let (code, reason) = client
        .recv_close(Duration::from_secs(3))
        .await
        .expect("会话到期应收到关闭帧");
    assert_eq!(code, 4002);
    assert_eq!(reason, "session_expired");
}

#[tokio::test]
async fn oversized_and_invalid_frames_are_policy_violations() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let env = harness(vec![("token-a", principal)]);
    let addr = spawn_server(env.router.clone()).await;

    // 超过 64KB 的帧。
    let mut too_large = connect_client(addr, &env.router, "token-a", None).await;
    too_large
        .send_text(&"a".repeat(64 * 1024 + 1))
        .await
        .expect("发送超限帧");
    let (code, reason) = too_large
        .recv_close(Duration::from_secs(2))
        .await
        .expect("超限帧应关闭连接");
    assert_eq!(code, 1008);
    assert_eq!(reason, "frame_too_large");

    // 二进制帧。
    let mut binary = connect_client(addr, &env.router, "token-a", None).await;
    binary
        .send_frame(0x2, &[1, 2, 3])
        .await
        .expect("发送二进制帧");
    let (code, reason) = binary
        .recv_close(Duration::from_secs(2))
        .await
        .expect("二进制帧应关闭连接");
    assert_eq!(code, 1008);
    assert_eq!(reason, "binary_not_supported");

    // 非法 JSON。
    let mut malformed = connect_client(addr, &env.router, "token-a", None).await;
    malformed
        .send_text("not-json")
        .await
        .expect("发送非法 JSON");
    let (code, reason) = malformed
        .recv_close(Duration::from_secs(2))
        .await
        .expect("非法 JSON 应关闭连接");
    assert_eq!(code, 1008);
    assert_eq!(reason, "invalid_json");

    // 缺少关联 ID 的帧无法回复，只能策略违规关闭。
    let mut missing_id = connect_client(addr, &env.router, "token-a", None).await;
    missing_id
        .send_json(&json!({ "v": 1, "type": "subscribe", "topic": "sys.user" }))
        .await
        .expect("发送缺少 ID 的帧");
    let (code, reason) = missing_id
        .recv_close(Duration::from_secs(2))
        .await
        .expect("缺少关联 ID 应关闭连接");
    assert_eq!(code, 1008);
    assert_eq!(reason, "invalid_frame_id");
}

#[tokio::test]
async fn subscription_limit_and_topic_authorization_errors() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &["script_a", "script_b"], i64::MAX);
    let user_no_tools = ids().next_id();
    let session_no_tools = ids().next_id();
    let limited = make_principal(user_no_tools, session_no_tools, "hash-b", &[], i64::MAX);
    let options = RealtimeOptions {
        limits: RealtimeLimits {
            max_subscriptions: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let env = harness_stub(
        StubAuth::new(vec![("token-a", principal), ("token-b", limited)]),
        options,
    );
    let addr = spawn_server(env.router.clone()).await;

    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    assert_eq!(
        subscribe(&mut client, "s1", "sys.user", None).await["ok"],
        true
    );
    assert_eq!(
        subscribe(&mut client, "s2", "script:script_a:*", None).await["ok"],
        true
    );
    let quota = subscribe(&mut client, "s3", "script:script_b:*", None).await;
    assert_eq!(quota["ok"], false);
    assert_eq!(quota["error"]["code"], 429);
    assert_eq!(quota["error"]["error_code"], "quota_exceeded");
    assert_eq!(quota["error"]["retryable"], false);
    assert_eq!(quota["error"]["details"]["reason"], "subscription_limit");
    assert_eq!(quota["error"]["details"]["limit"], 2);

    // 取消订阅释放名额后可再次订阅。
    let reply = unsubscribe(&mut client, "u1", "script:script_a:*").await;
    assert_eq!(reply["ok"], true);
    assert_eq!(
        subscribe(&mut client, "s4", "script:script_b:*", None).await["ok"],
        true
    );

    // 未持有脚本权限码：拒绝并给出缺失权限码。
    let mut denied = connect_client(addr, &env.router, "token-b", None).await;
    let reply = subscribe(&mut denied, "deny", "script:script_a:*", None).await;
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["error"]["code"], 403);
    assert_eq!(reply["error"]["error_code"], "forbidden");
    assert_eq!(reply["error"]["details"]["tool"], "script_a");
}

#[tokio::test]
async fn heartbeat_pings_and_disconnects_without_pong() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let options = RealtimeOptions {
        timings: RealtimeTimings {
            heartbeat_interval: Duration::from_millis(50),
            pong_timeout: Duration::from_millis(200),
        },
        ..Default::default()
    };
    let env = harness_stub(StubAuth::new(vec![("token-a", principal)]), options);
    let addr = spawn_server(env.router.clone()).await;

    // 不回复 Pong 的客户端会先收到 Ping，随后在 90 秒等价窗口（测试用 200ms）后被断开。
    let mut silent = connect_client(addr, &env.router, "token-a", None).await;
    let frame = silent
        .recv_frame(Duration::from_secs(2))
        .await
        .expect("应收到心跳 Ping");
    assert_eq!(frame.opcode, 0x9, "心跳帧应为 Ping");
    let (code, reason) = silent
        .recv_close(Duration::from_secs(2))
        .await
        .expect("无 Pong 应被断开");
    assert_eq!(code, 1001);
    assert_eq!(reason, "heartbeat_timeout");

    // 自动回复 Pong 的客户端在超过窗口后仍可正常收发。
    let mut alive = connect_client(addr, &env.router, "token-a", None).await;
    alive.enable_auto_pong();
    alive
        .pump_for(Duration::from_millis(400))
        .await
        .expect("保持连接期间不应断开");
    let reply = subscribe(&mut alive, "alive", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
}

#[tokio::test]
async fn send_queue_overflow_closes_with_4004() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let options = RealtimeOptions {
        limits: RealtimeLimits {
            max_queue_frames: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let env = harness_stub(StubAuth::new(vec![("token-a", principal)]), options);
    let addr = spawn_server(env.router.clone()).await;

    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);

    // 连续投递两条事件，第二条入队时超过帧上限，连接以 4004 慢消费者关闭。
    env.gateway
        .emit_user_event(user, &EventSignal::new("notify.created", 1))
        .await
        .expect("写入事件 1");
    env.gateway
        .emit_user_event(user, &EventSignal::new("notify.created", 2))
        .await
        .expect("写入事件 2");
    for (target, message) in env.backend.drain_published() {
        env.gateway.deliver_user_event(target, message);
    }
    let (code, reason) = client
        .recv_close(Duration::from_secs(2))
        .await
        .expect("慢消费者应收到关闭帧");
    assert_eq!(code, 4004);
    assert_eq!(reason, "slow_consumer");
}

#[tokio::test]
async fn fanout_failure_keeps_stream_entry_and_returns_cursor() {
    let user = ids().next_id();
    let session = ids().next_id();
    let principal = make_principal(user, session, "hash-a", &[], i64::MAX);
    let env = harness(vec![("token-a", principal)]);
    env.backend.set_fail_publish(true);

    let event = EventSignal::new("notify.created", 42).with_resource("notification", "n-42");
    let cursor = env
        .gateway
        .emit_user_event(user, &event)
        .await
        .expect("发布失败不应让事件流写入失败");
    assert!(!cursor.is_empty());
    assert!(
        env.backend.drain_published().is_empty(),
        "发布失败时不应产生扇出消息"
    );
    let read = env
        .backend
        .read_after(user, None, 10)
        .await
        .expect("读取事件流失败");
    assert_eq!(read.entries.len(), 1, "事件仍应写入流缓冲");
    assert_eq!(read.entries[0].id, cursor);
    let stored: EventSignal =
        serde_json::from_slice(&read.entries[0].payload).expect("流载荷应为事件信号");
    assert_eq!(stored, event);

    // 恢复发布后同一连接仍能收到后续事件。
    env.backend.set_fail_publish(false);
    let addr = spawn_server(env.router.clone()).await;
    let mut client = connect_client(addr, &env.router, "token-a", None).await;
    let reply = subscribe(&mut client, "sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    let live_cursor = emit_and_deliver(
        &env.gateway,
        &env.backend,
        user,
        &EventSignal::new("notify.created", 43),
    )
    .await;
    let frame = client
        .recv_text(Duration::from_secs(2))
        .await
        .expect("应收到后续实时事件");
    assert_eq!(frame["cursor"], live_cursor);
}

// ---------------------------------------------------------------------------
// 依赖本地 PostgreSQL / Redis / NATS 的端到端集成测试（默认忽略）。
// ---------------------------------------------------------------------------

fn env_or(key: &str, fallback: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| fallback.to_owned())
}

/// 创建真实登录用户并完成一次登录，返回 `(principal, access_token, username)`。
async fn real_login(
    auth: &Arc<dyn AuthService>,
    connection: &mut sqlx::PgConnection,
) -> (Principal, String, String) {
    let user_id = ids().next_id();
    let workspace_id = lingsense_store::WorkspaceScope::bootstrap().workspace_id();
    let username = format!("rt_{}", user_id.as_i64());
    let password = "Realtime#12345".to_owned();
    let password_hash = lingsense_auth::hash_password(&password).expect("哈希密码失败");
    sqlx::query(
        "INSERT INTO sys_users (id, username, nickname, password_hash, status)
         VALUES ($1, $2, $3, $4, 'active')",
    )
    .bind(user_id.as_i64())
    .bind(&username)
    .bind("实时集成测试用户")
    .bind(password_hash)
    .execute(&mut *connection)
    .await
    .expect("创建测试用户失败");
    sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind(user_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("创建测试成员归属失败");
    let session = auth
        .login(
            LoginRequest {
                workspace_id: None,
                identifier: username.clone(),
                password,
                remember_me: false,
            },
            ClientInfo::default(),
        )
        .await
        .expect("登录测试用户失败");
    let token = session.access_token.clone();
    let principal = session.principal.clone();
    (principal, token, username)
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL、Redis 与 NATS"]
async fn real_gateway_101_push_resume_window_expiry_and_cross_instance_fanout() {
    let database_url = env_or(
        "DATABASE_URL",
        "postgres://lemon:lemon@localhost:5432/lingsense",
    );
    let redis_url = env_or("REDIS_URL", "redis://:123123@localhost:6379");
    let nats_url = env_or("NATS_URL", "nats://lemon:lemon@localhost:4222");
    let database = lingsense_store::Database::connect(&database_url, 8, ids())
        .await
        .expect("连接 PostgreSQL 失败");
    database.migrate().await.expect("数据库迁移失败");
    let mut connection = sqlx::PgConnection::connect(&database_url)
        .await
        .expect("直连 PostgreSQL 失败");
    let redis = lingsense_store::RedisOps::connect(&redis_url)
        .await
        .expect("连接 Redis 失败");
    let nats = lingsense_mq::Nats::connect(&nats_url, "LINGSENSE_RUNS")
        .await
        .expect("连接 NATS 失败");

    let sessions = Arc::new(lingsense_auth::RedisSessionStore::new(redis.clone()));
    let settings = lingsense_auth::AuthSettings {
        session_ttl_seconds: 3_600,
        remember_ttl_seconds: 3_600,
        login_max_failures: 100,
        login_failure_window_seconds: 60,
    };
    let auth: Arc<dyn AuthService> = Arc::new(lingsense_auth::DefaultAuthService::new(
        database.clone(),
        sessions,
        settings,
    ));
    let (principal_1, token_1, _) = real_login(&auth, &mut connection).await;
    let user_1 = match principal_1.subject() {
        Subject::User { id, .. } => *id,
        _ => panic!("登录主体应为用户"),
    };
    let (principal_2, token_2, _) = real_login(&auth, &mut connection).await;
    let user_2 = match principal_2.subject() {
        Subject::User { id, .. } => *id,
        _ => panic!("登录主体应为用户"),
    };

    // 实例 A 与 B 共享 Redis / NATS，各自拥有连接注册表与扇出监听。
    let build_gateway = |options: RealtimeOptions| {
        let store = Arc::new(lingsense_api::realtime::ticket::RedisTicketStore::new(
            redis.clone(),
        ));
        let backend = Arc::new(lingsense_api::realtime::backend::RedisNatsBackend::new(
            redis.clone(),
            nats.clone(),
        ));
        Arc::new(RealtimeGateway::new(
            auth.clone(),
            ids(),
            options,
            store,
            backend,
        ))
    };
    let gateway_a = build_gateway(RealtimeOptions::default());
    let gateway_b = build_gateway(RealtimeOptions::default());
    let window_options = RealtimeOptions {
        limits: RealtimeLimits {
            stream_max_len: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let gateway_c = build_gateway(window_options);
    let fanout_a = realtime::spawn_fanout_listener(gateway_a.clone(), nats.clone())
        .await
        .expect("启动实例 A 扇出监听失败");
    let fanout_b = realtime::spawn_fanout_listener(gateway_b.clone(), nats.clone())
        .await
        .expect("启动实例 B 扇出监听失败");
    let fanout_c = realtime::spawn_fanout_listener(gateway_c.clone(), nats.clone())
        .await
        .expect("启动实例 C 扇出监听失败");
    let router_a = full_router(gateway_a.clone(), auth.clone());
    let router_b = full_router(gateway_b.clone(), auth.clone());
    let router_c = full_router(gateway_c.clone(), auth.clone());
    let addr_a = spawn_server(router_a.clone()).await;
    let addr_b = spawn_server(router_b.clone()).await;
    let addr_c = spawn_server(router_c.clone()).await;

    // 101 真实升级 + 订阅个人主题。
    let mut client_a = connect_client(addr_a, &router_a, &token_1, None).await;
    let reply = subscribe(&mut client_a, "a-sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    assert!(reply["data"]["cursor"].is_null(), "新用户事件流应为空");

    // 实例 A 发布事件：本实例连接收到，游标来自真实 Redis Stream。
    let event_1 =
        EventSignal::new("notify.created", now_ms()).with_resource("notification", "real-1");
    let cursor_1 = gateway_a
        .emit_user_event(user_1, &event_1)
        .await
        .expect("写入事件 1 失败");
    let frame_1 = client_a
        .recv_text(Duration::from_secs(3))
        .await
        .expect("实例 A 连接应收到事件 1");
    assert_eq!(frame_1["cursor"], cursor_1);
    assert_eq!(frame_1["event"]["resource"]["id"], "real-1");

    // 实例 B 的连接同样收到 A 发布的事件（跨实例 NATS core 扇出）。
    let mut client_b = connect_client(addr_b, &router_b, &token_1, None).await;
    let reply = subscribe(&mut client_b, "b-sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["cursor"], cursor_1, "B 订阅起点为当前末尾");
    let event_2 =
        EventSignal::new("notify.created", now_ms()).with_resource("notification", "real-2");
    let cursor_2 = gateway_a
        .emit_user_event(user_1, &event_2)
        .await
        .expect("写入事件 2 失败");
    let frame_a = client_a
        .recv_text(Duration::from_secs(3))
        .await
        .expect("实例 A 连接应收到事件 2");
    let frame_b = client_b
        .recv_text(Duration::from_secs(3))
        .await
        .expect("实例 B 连接应收到事件 2");
    assert_eq!(frame_a["cursor"], cursor_2);
    assert_eq!(frame_b["cursor"], cursor_2);
    drop(client_a);
    drop(client_b);
    wait_until(
        || gateway_a.local_connection_count() == 0 && gateway_b.local_connection_count() == 0,
        Duration::from_secs(3),
        "旧连接注销",
    )
    .await;

    // 断线期间写入事件 3、4；重连带游标 c2 订阅后补齐，随后实时事件 5 不丢不重。
    let cursor_3 = gateway_a
        .emit_user_event(user_1, &EventSignal::new("notify.created", now_ms()))
        .await
        .expect("写入事件 3 失败");
    let cursor_4 = gateway_a
        .emit_user_event(user_1, &EventSignal::new("notify.created", now_ms()))
        .await
        .expect("写入事件 4 失败");
    let mut resumed = connect_client(addr_a, &router_a, &token_1, None).await;
    let reply = subscribe(&mut resumed, "resume", "sys.user", Some(&cursor_2)).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    assert_eq!(reply["data"]["cursor"], cursor_2);
    let backfill = [
        resumed
            .recv_text(Duration::from_secs(3))
            .await
            .expect("补发事件 3"),
        resumed
            .recv_text(Duration::from_secs(3))
            .await
            .expect("补发事件 4"),
    ];
    assert_eq!(backfill[0]["cursor"], cursor_3);
    assert_eq!(backfill[1]["cursor"], cursor_4);
    let cursor_5 = gateway_a
        .emit_user_event(user_1, &EventSignal::new("notify.created", now_ms()))
        .await
        .expect("写入事件 5 失败");
    let live = resumed
        .recv_text(Duration::from_secs(3))
        .await
        .expect("实时事件 5");
    assert_eq!(live["cursor"], cursor_5);
    drop(resumed);

    // 窗口过期：实例 C 的事件流只保留 3 条，旧游标触发 windowExpired 标志。
    let mut window_cursors = Vec::new();
    for index in 0..5 {
        let cursor = gateway_c
            .emit_user_event(user_2, &EventSignal::new("notify.created", index))
            .await
            .expect("写入窗口测试事件失败");
        window_cursors.push(cursor);
    }
    let last_window_cursor = window_cursors.last().expect("至少一条事件").clone();
    let mut window_client = connect_client(addr_c, &router_c, &token_2, None).await;
    let reply = subscribe(
        &mut window_client,
        "window",
        "sys.user",
        Some(&window_cursors[0]),
    )
    .await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], true);
    assert_eq!(reply["data"]["cursor"], last_window_cursor);
    window_client
        .expect_no_frame(Duration::from_millis(300))
        .await;
    let cursor_live = gateway_c
        .emit_user_event(
            user_2,
            &EventSignal::new("notify.created", now_ms())
                .with_resource("notification", "after-window"),
        )
        .await
        .expect("写入窗口后事件失败");
    let live = window_client
        .recv_text(Duration::from_secs(3))
        .await
        .expect("窗口过期后应能继续接收实时事件");
    assert_eq!(live["cursor"], cursor_live);
    drop(window_client);

    // 清理测试数据。
    fanout_a.abort();
    fanout_b.abort();
    fanout_c.abort();
    let _ = auth.logout(&principal_1).await;
    let _ = auth.logout(&principal_2).await;
    for user in [user_1, user_2] {
        let _ = redis
            .delete(&lingsense_api::realtime::backend::user_stream_key(user))
            .await;
    }
    sqlx::query("DELETE FROM sys_login_logs WHERE user_id = $1 OR user_id = $2")
        .bind(user_1.as_i64())
        .bind(user_2.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理登录日志失败");
    sqlx::query("DELETE FROM sys_memberships WHERE user_id = $1 OR user_id = $2")
        .bind(user_1.as_i64())
        .bind(user_2.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理成员归属失败");
    sqlx::query("DELETE FROM sys_users WHERE id = $1 OR id = $2")
        .bind(user_1.as_i64())
        .bind(user_2.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试用户失败");
}

/// 可在运行期切换追加/发布失败的测试事件后端包装器。
struct FlakyBackend {
    inner: Arc<dyn EventBackend>,
    fail_append: AtomicBool,
    fail_publish: AtomicBool,
}

impl FlakyBackend {
    fn new(inner: Arc<dyn EventBackend>) -> Self {
        Self {
            inner,
            fail_append: AtomicBool::new(false),
            fail_publish: AtomicBool::new(false),
        }
    }

    fn set_fail_append(&self, fail: bool) {
        self.fail_append.store(fail, Ordering::SeqCst);
    }

    fn set_fail_publish(&self, fail: bool) {
        self.fail_publish.store(fail, Ordering::SeqCst);
    }
}

#[async_trait]
impl EventBackend for FlakyBackend {
    async fn append(
        &self,
        user_id: SnowflakeId,
        payload: &[u8],
        max_len: u64,
        ttl_seconds: u64,
    ) -> Result<String, BackendError> {
        if self.fail_append.load(Ordering::SeqCst) {
            return Err(BackendError::Fanout(
                "simulated event stream append failure".to_owned(),
            ));
        }
        self.inner
            .append(user_id, payload, max_len, ttl_seconds)
            .await
    }

    async fn last_cursor(&self, user_id: SnowflakeId) -> Result<Option<String>, BackendError> {
        self.inner.last_cursor(user_id).await
    }

    async fn read_after(
        &self,
        user_id: SnowflakeId,
        cursor: Option<&str>,
        count: usize,
    ) -> Result<StreamRead, BackendError> {
        self.inner.read_after(user_id, cursor, count).await
    }

    async fn publish(
        &self,
        user_id: SnowflakeId,
        message: &UserEventMessage,
    ) -> Result<(), BackendError> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err(BackendError::Fanout(
                "simulated event publish failure".to_owned(),
            ));
        }
        self.inner.publish(user_id, message).await
    }
}

/// 实时 + 个人消息 + 统一发送 + 通知 + 待办路由组合：覆盖真实 WebSocket 与 REST 链路。
fn full_router_with_messages(
    gateway: Arc<RealtimeGateway>,
    auth: Arc<dyn AuthService>,
    messages: Arc<MessageService>,
    notifications: Arc<NotificationService>,
    todos: Arc<TodoService>,
    inbox: Arc<UnifiedSendService>,
) -> Router {
    let gate = Gate::new(
        Arc::new(UrlWhitelist::new(["/api/v1/auth/login"])),
        auth.clone(),
    );
    let crypto_layer = LayerState {
        context: Some(
            CryptoContext::from_private_hex(TEST_PRIVATE_KEY)
                .expect("测试私钥合法")
                .with_required_paths(vec![WS_PATH.to_owned()]),
        ),
        scripts: None,
    };
    let message_state = MessageState {
        auth: auth.clone(),
        service: messages,
    };
    let notification_state = NotificationState {
        auth: auth.clone(),
        service: notifications,
    };
    let todo_state = TodoState {
        auth: auth.clone(),
        service: todos,
    };
    let inbox_state = InboxState {
        auth: auth.clone(),
        service: inbox,
    };
    Router::new()
        .merge(realtime::router().with_state(gateway))
        .merge(lingsense_api::message::router().with_state(message_state))
        .merge(lingsense_api::inbox::router().with_state(inbox_state))
        .merge(lingsense_api::notification::router().with_state(notification_state))
        .merge(lingsense_api::todo::router().with_state(todo_state))
        .layer(middleware::from_fn(envelope::layer))
        .layer(middleware::from_fn_with_state(gate, whitelist::layer))
        .layer(middleware::from_fn(request_log::layer))
        .layer(middleware::from_fn_with_state(
            crypto_layer,
            lingsense_api::crypto::layer,
        ))
        .layer(middleware::from_fn_with_state(ids(), request_id::layer))
}

async fn request_json(
    router: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).expect("构造请求"))
        .await
        .expect("路由执行失败");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

async fn request_json_body(
    router: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(
            builder
                .body(Body::from(
                    serde_json::to_vec(&body).expect("序列化请求体失败"),
                ))
                .expect("构造请求"),
        )
        .await
        .expect("路由执行失败");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体")
        .to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

fn caller_from_principal(principal: &Principal) -> ScriptCaller {
    let visibility = principal.visibility();
    let permissions = if principal.is_super_admin() {
        vec!["*".to_owned()]
    } else {
        principal
            .permissions()
            .iter()
            .map(|tool| tool.as_str().to_owned())
            .collect()
    };
    ScriptCaller {
        user_id: principal.subject().actor_user_id(),
        dept_id: principal.dept_id(),
        data_scope: ScriptDataScope::new(
            visibility.all,
            visibility.dept_ids.clone(),
            visibility.self_id,
        ),
        permissions,
    }
}

async fn login_in_workspace(
    auth: &Arc<dyn AuthService>,
    username: &str,
    password: &str,
    workspace_id: SnowflakeId,
) -> (Principal, String) {
    let session = auth
        .login(
            LoginRequest {
                workspace_id: Some(workspace_id),
                identifier: username.to_owned(),
                password: password.to_owned(),
                remember_me: false,
            },
            ClientInfo::default(),
        )
        .await
        .expect("登录测试用户失败");
    (session.principal, session.access_token)
}

async fn count_workspace_messages(
    connection: &mut sqlx::PgConnection,
    workspace_id: SnowflakeId,
) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(connection)
        .await
        .expect("统计消息数量失败")
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL、Redis 与 NATS"]
async fn real_message_send_script_pushes_message_created_and_serves_personal_api() {
    let database_url = env_or(
        "DATABASE_URL",
        "postgres://lemon:lemon@localhost:5432/lingsense",
    );
    let redis_url = env_or("REDIS_URL", "redis://:123123@localhost:6379");
    let nats_url = env_or("NATS_URL", "nats://lemon:lemon@localhost:4222");
    let database = lingsense_store::Database::connect(&database_url, 8, ids())
        .await
        .expect("连接 PostgreSQL 失败");
    database.migrate().await.expect("数据库迁移失败");
    let mut connection = sqlx::PgConnection::connect(&database_url)
        .await
        .expect("直连 PostgreSQL 失败");
    let redis = lingsense_store::RedisOps::connect(&redis_url)
        .await
        .expect("连接 Redis 失败");
    let nats = lingsense_mq::Nats::connect(&nats_url, "LINGSENSE_RUNS")
        .await
        .expect("连接 NATS 失败");

    let sessions = Arc::new(lingsense_auth::RedisSessionStore::new(redis.clone()));
    let settings = lingsense_auth::AuthSettings {
        session_ttl_seconds: 3_600,
        remember_ttl_seconds: 3_600,
        login_max_failures: 100,
        login_failure_window_seconds: 60,
    };
    let auth: Arc<dyn AuthService> = Arc::new(lingsense_auth::DefaultAuthService::new(
        database.clone(),
        sessions,
        settings,
    ));

    // 独立测试工作区：隔离全员发送的收件人快照。
    let workspace_id = ids().next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'message-e2e-test')")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    let sender_id = ids().next_id();
    let alice_id = ids().next_id();
    let bob_id = ids().next_id();
    let offline_id = ids().next_id();
    let disabled_id = ids().next_id();
    let outsider_id = ids().next_id();
    let password = "Message#12345";
    let password_hash = lingsense_auth::hash_password(password).expect("哈希密码失败");
    let user_specs = [
        (sender_id, "active", true, true),
        (alice_id, "active", true, false),
        (bob_id, "active", true, false),
        (offline_id, "active", true, false),
        (disabled_id, "disabled", true, false),
        (outsider_id, "active", false, false),
    ];
    let mut user_ids = Vec::new();
    for (user_id, status, in_test_workspace, super_admin) in user_specs {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status, is_super_admin)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(user_id.as_i64())
        .bind(format!("msg_{}", user_id.as_i64()))
        .bind("消息端到端测试用户")
        .bind(&password_hash)
        .bind(status)
        .bind(super_admin)
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
        let membership_workspace = if in_test_workspace {
            workspace_id
        } else {
            lingsense_store::WorkspaceScope::bootstrap().workspace_id()
        };
        sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
            .bind(membership_workspace.as_i64())
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("创建测试成员归属失败");
        user_ids.push(user_id);
    }
    let (sender_principal, _sender_token) = login_in_workspace(
        &auth,
        &format!("msg_{}", sender_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (alice_principal, alice_token) = login_in_workspace(
        &auth,
        &format!("msg_{}", alice_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (bob_principal, bob_token) = login_in_workspace(
        &auth,
        &format!("msg_{}", bob_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (offline_principal, offline_token) = login_in_workspace(
        &auth,
        &format!("msg_{}", offline_id.as_i64()),
        password,
        workspace_id,
    )
    .await;

    // 真实实时网关 + 消息服务（事务提交后推送 message.created）。
    let redis_backend: Arc<dyn EventBackend> = Arc::new(
        lingsense_api::realtime::backend::RedisNatsBackend::new(redis.clone(), nats.clone()),
    );
    let flaky_backend = Arc::new(FlakyBackend::new(redis_backend));
    let gateway = Arc::new(RealtimeGateway::new(
        auth.clone(),
        ids(),
        RealtimeOptions::default(),
        Arc::new(lingsense_api::realtime::ticket::RedisTicketStore::new(
            redis.clone(),
        )),
        flaky_backend.clone(),
    ));
    let fanout = realtime::spawn_fanout_listener(gateway.clone(), nats.clone())
        .await
        .expect("启动扇出监听失败");
    let messages = Arc::new(
        MessageService::new(database.clone())
            .with_notifier(Arc::new(RealtimeMessageNotifier::new(gateway.clone()))),
    );
    let notifications = Arc::new(NotificationService::new(database.clone()));
    let todos = Arc::new(TodoService::new(database.clone()));
    let inbox = Arc::new(UnifiedSendService::from_services(
        database.clone(),
        Arc::clone(&messages),
        Arc::clone(&notifications),
        Arc::clone(&todos),
    ));
    let router = full_router_with_messages(
        gateway.clone(),
        auth.clone(),
        messages.clone(),
        notifications,
        todos,
        inbox,
    );
    let addr = spawn_server(router.clone()).await;

    // 装载真实 scripts/message_send 包，调用者来自真实登录的超级管理员主体。
    let scripts_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
    let script_config =
        ScriptRuntimeConfig::new(scripts_root, workspace_id, ids(), ScriptLimits::default())
            .with_message(Arc::new(ScriptMessageSender::new(
                messages.clone(),
                tokio::runtime::Handle::current(),
            )));
    let runtime = tokio::task::spawn_blocking(move || ScriptRuntime::load(script_config))
        .await
        .expect("脚本装载任务失败")
        .expect("脚本装载失败");
    let caller = caller_from_principal(&sender_principal);
    assert!(caller.has_permission("message_send"));
    assert!(caller.has_permission("message_send_send"));

    // Alice 在线订阅个人主题；初始事件流为空。
    let mut alice_ws = connect_client(addr, &router, &alice_token, None).await;
    let reply = subscribe(&mut alice_ws, "alice-sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    assert!(reply["data"]["cursor"].is_null(), "新用户事件流应为空");

    // 全员发送：4 个启用且属于当前工作区的成员落库并各收到一条 message.created。
    let all_sent = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({ "recipients": "all", "title": "全员通知", "content": "全员正文" }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("全员发送脚本应成功");
    assert_eq!(all_sent.result["recipientCount"], 4);
    let all_ids: Vec<String> = all_sent.result["messageIds"]
        .as_array()
        .expect("消息 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("消息 ID 字符串").to_owned())
        .collect();
    assert_eq!(all_ids.len(), 4);

    let alice_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到 message.created");
    assert_eq!(alice_frame["type"], "event");
    assert_eq!(alice_frame["topic"], "sys.user");
    let alice_cursor_all = alice_frame["cursor"].as_str().expect("游标").to_owned();
    assert!(parse_cursor(&alice_cursor_all).is_some());
    assert_eq!(alice_frame["event"]["type"], "message.created");
    assert_eq!(alice_frame["event"]["resource"]["kind"], "message");
    assert!(alice_frame["event"]["ts"].as_i64().unwrap_or_default() > 0);
    assert!(
        alice_frame["event"].get("data").is_none(),
        "message.created 信号不得携带正文负载"
    );
    let alice_message_id = alice_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID")
        .to_owned();
    assert!(all_ids.contains(&alice_message_id));

    // 个人接口与数据库均按收件人可见；停用与跨工作区用户没有记录。
    for token in [&alice_token, &bob_token, &offline_token] {
        let (status, body) = request_json(&router, "GET", "/api/v1/messages", Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["total"], 1);
        let item = &body["data"]["items"][0];
        assert_eq!(item["title"], "全员通知");
        assert_eq!(item["content"], "全员正文");
        assert_eq!(item["level"], "info");
        assert!(item["readAt"].is_null());
        assert!(item["createdAt"].as_i64().unwrap_or_default() > 0);
        let item_id = item["id"].as_str().expect("消息 ID");
        assert!(all_ids.iter().any(|id| id == item_id));
    }
    let sender_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_messages WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(sender_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询发送者消息数量失败");
    assert_eq!(sender_count, 1, "全员发送应包含启用中的发送者本人");
    for user in [disabled_id, outsider_id] {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_messages WHERE workspace_id = $1 AND recipient_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(user.as_i64())
        .fetch_one(&mut connection)
        .await
        .expect("查询收件人消息数量失败");
        assert_eq!(count, 0, "停用或跨工作区用户不应收到消息");
    }
    let sender_rows: Vec<i64> = sqlx::query_scalar(
        "SELECT sender_id FROM sys_messages WHERE workspace_id = $1 AND title = '全员通知'",
    )
    .bind(workspace_id.as_i64())
    .fetch_all(&mut connection)
    .await
    .expect("查询发送者失败");
    assert_eq!(sender_rows.len(), 4);
    assert!(sender_rows.iter().all(|id| *id == sender_id.as_i64()));

    // Bob 离线：通过个人接口查看未读、单条已读，并验证不能操作他人消息。
    let (status, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["unreadCount"], 1);
    let (_, bob_list) = request_json(&router, "GET", "/api/v1/messages", Some(&bob_token)).await;
    let bob_all_message_id = bob_list["data"]["items"][0]["id"]
        .as_str()
        .expect("bob 消息 ID")
        .to_owned();
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/messages/{bob_all_message_id}/read"),
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["id"], bob_all_message_id);
    let bob_read_at = body["data"]["readAt"].as_i64().expect("已读时间");
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/messages/{bob_all_message_id}/read"),
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["readAt"], bob_read_at, "重复标记应幂等");
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 0);
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/messages/{bob_all_message_id}/read"),
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found", "标记他人消息按不存在处理");

    // Bob 从历史起点带游标重连：补发离线期间的全员消息信号。
    let mut bob_ws = connect_client(addr, &router, &bob_token, None).await;
    let reply = subscribe(&mut bob_ws, "bob-backfill", "sys.user", Some("0-0")).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    let bob_frame = bob_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("bob 应收到补发的全员消息信号");
    let bob_cursor_all = bob_frame["cursor"].as_str().expect("游标").to_owned();
    assert_eq!(bob_frame["event"]["type"], "message.created");
    assert_eq!(bob_frame["event"]["resource"]["id"], bob_all_message_id);
    assert!(bob_frame["event"].get("data").is_none());
    drop(bob_ws);
    wait_until(
        || gateway.local_connection_count() == 1,
        Duration::from_secs(3),
        "bob 旧连接注销",
    )
    .await;

    // 定向发送：重复用户 ID 去重；只有 alice/bob 落库并收到信号。
    let targeted_sent = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({
                "recipients": [
                    bob_id.to_string(),
                    alice_id.to_string(),
                    bob_id.to_string()
                ],
                "title": "定向通知",
                "content": "定向正文",
                "level": "warning"
            }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("定向发送脚本应成功");
    assert_eq!(targeted_sent.result["recipientCount"], 2);
    let targeted_ids: Vec<String> = targeted_sent.result["messageIds"]
        .as_array()
        .expect("消息 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("消息 ID 字符串").to_owned())
        .collect();
    assert_eq!(targeted_ids.len(), 2);

    let alice_target_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到定向消息信号");
    let alice_cursor_target = alice_target_frame["cursor"].as_str().expect("游标");
    assert!(
        parse_cursor(alice_cursor_target) > parse_cursor(&alice_cursor_all),
        "同一用户的事件游标应单调递增"
    );
    assert_eq!(alice_target_frame["event"]["type"], "message.created");
    assert_eq!(alice_target_frame["event"]["resource"]["kind"], "message");
    let alice_target_id = alice_target_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID");
    assert!(targeted_ids.iter().any(|id| id == alice_target_id));
    assert!(alice_target_frame["event"].get("data").is_none());

    let (_, bob_list) = request_json(&router, "GET", "/api/v1/messages", Some(&bob_token)).await;
    assert_eq!(bob_list["data"]["total"], 2);
    let bob_target_item = &bob_list["data"]["items"][0];
    assert_eq!(bob_target_item["title"], "定向通知");
    assert_eq!(bob_target_item["content"], "定向正文");
    assert_eq!(bob_target_item["level"], "warning");
    let bob_target_message_id = bob_target_item["id"].as_str().expect("bob 定向消息 ID");
    assert!(targeted_ids.iter().any(|id| id == bob_target_message_id));
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 1);
    let sender_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_messages WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(sender_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询发送者消息数量失败");
    assert_eq!(sender_count, 1, "定向消息不应投递给未指定的发送者");
    let offline_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_messages WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(offline_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询离线用户消息数量失败");
    assert_eq!(offline_count, 1, "定向消息不应投递给未指定的离线用户");

    // Bob 带上次游标重连：只补发定向消息，不重复补发全员消息。
    let mut bob_ws = connect_client(addr, &router, &bob_token, None).await;
    let reply = subscribe(&mut bob_ws, "bob-resume", "sys.user", Some(&bob_cursor_all)).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    assert_eq!(reply["data"]["cursor"], bob_cursor_all);
    let bob_target_frame = bob_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("bob 应收到补发的定向消息信号");
    let bob_cursor_target = bob_target_frame["cursor"].as_str().expect("游标");
    assert!(
        parse_cursor(bob_cursor_target) > parse_cursor(&bob_cursor_all),
        "重连续传游标应前进"
    );
    assert_eq!(bob_target_frame["event"]["type"], "message.created");
    assert_eq!(
        bob_target_frame["event"]["resource"]["id"],
        bob_target_message_id
    );
    assert!(bob_target_frame["event"].get("data").is_none());
    bob_ws.expect_no_frame(Duration::from_millis(300)).await;
    drop(bob_ws);

    // Bob 全部标记已读。
    let (status, body) = request_json(
        &router,
        "POST",
        "/api/v1/messages/read-all",
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["updated"], 1);
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 0);

    // 非法收件人与非法级别整批失败：无落库、无信号。
    let before_failures = count_workspace_messages(&mut connection, workspace_id).await;
    assert_eq!(before_failures, 6);
    let invalid_failures = [
        json!({
            "recipients": [alice_id.to_string(), disabled_id.to_string()],
            "title": "失败通知",
            "content": "正文"
        }),
        json!({
            "recipients": [alice_id.to_string(), outsider_id.to_string()],
            "title": "失败通知",
            "content": "正文"
        }),
        json!({
            "recipients": "all",
            "title": "失败通知",
            "content": "正文",
            "level": "fatal"
        }),
    ];
    for args in invalid_failures {
        let error = runtime
            .invoke_with_caller(
                "message_send",
                Some("send"),
                args,
                InvocationChannel::Api,
                Some(caller.clone()),
            )
            .await
            .expect_err("非法发送必须整批失败");
        assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    }
    assert_eq!(
        count_workspace_messages(&mut connection, workspace_id).await,
        before_failures,
        "失败发送不得留下任何消息"
    );
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;

    // 模拟数据库写入失败：触发器中止插入，整批回滚且不产生信号。
    sqlx::raw_sql(
        "DROP TRIGGER IF EXISTS lingsense_test_fail_message_insert_trigger ON sys_messages;
         DROP FUNCTION IF EXISTS lingsense_test_fail_message_insert();
         CREATE FUNCTION lingsense_test_fail_message_insert() RETURNS trigger AS $$
         BEGIN
             IF NEW.title = '__force_fail__' THEN
                 RAISE EXCEPTION 'simulated message insert failure';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql;
         CREATE TRIGGER lingsense_test_fail_message_insert_trigger
         BEFORE INSERT ON sys_messages
         FOR EACH ROW EXECUTE FUNCTION lingsense_test_fail_message_insert();",
    )
    .execute(&mut connection)
    .await
    .expect("创建测试触发器失败");
    let error = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({ "recipients": "all", "title": "__force_fail__", "content": "正文" }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect_err("写入失败必须整批失败");
    assert!(matches!(error, ScriptError::Runtime { .. }), "{error:?}");
    assert_eq!(
        count_workspace_messages(&mut connection, workspace_id).await,
        before_failures,
        "写入失败不得留下部分消息"
    );
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    sqlx::raw_sql(
        "DROP TRIGGER IF EXISTS lingsense_test_fail_message_insert_trigger ON sys_messages;
         DROP FUNCTION IF EXISTS lingsense_test_fail_message_insert();",
    )
    .execute(&mut connection)
    .await
    .expect("清理测试触发器失败");

    // 实时扇出失败：消息仍成功落库，脚本仍返回成功，仅缺少实时帧。
    flaky_backend.set_fail_publish(true);
    let publish_failed = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({
                "recipients": [alice_id.to_string()],
                "title": "发布失败通知",
                "content": "正文"
            }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("NATS 扇出失败不应让发送失败");
    assert_eq!(publish_failed.result["recipientCount"], 1);
    let (_, alice_list) =
        request_json(&router, "GET", "/api/v1/messages", Some(&alice_token)).await;
    assert_eq!(alice_list["data"]["total"], 3);
    assert_eq!(alice_list["data"]["items"][0]["title"], "发布失败通知");
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    flaky_backend.set_fail_publish(false);

    // 实时事件流追加失败：消息仍成功落库，脚本仍返回成功，仅缺少实时帧。
    flaky_backend.set_fail_append(true);
    let append_failed = runtime
        .invoke_with_caller(
            "message_send",
            Some("send"),
            json!({
                "recipients": [alice_id.to_string()],
                "title": "追加失败通知",
                "content": "正文"
            }),
            InvocationChannel::Api,
            Some(caller.clone()),
        )
        .await
        .expect("事件流追加失败不应让发送失败");
    assert_eq!(append_failed.result["recipientCount"], 1);
    let (_, alice_list) =
        request_json(&router, "GET", "/api/v1/messages", Some(&alice_token)).await;
    assert_eq!(alice_list["data"]["total"], 4);
    assert_eq!(alice_list["data"]["items"][0]["title"], "追加失败通知");
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    flaky_backend.set_fail_append(false);

    // 清理测试数据与资源。
    drop(alice_ws);
    fanout.abort();
    let _ = auth.logout(&sender_principal).await;
    let _ = auth.logout(&alice_principal).await;
    let _ = auth.logout(&bob_principal).await;
    let _ = auth.logout(&offline_principal).await;
    for user in [
        sender_id,
        alice_id,
        bob_id,
        offline_id,
        disabled_id,
        outsider_id,
    ] {
        let _ = redis
            .delete(&lingsense_api::realtime::backend::user_stream_key(user))
            .await;
    }
    let raw_user_ids: Vec<i64> = user_ids.iter().map(|id| id.as_i64()).collect();
    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试消息失败");
    sqlx::query("DELETE FROM sys_login_logs WHERE user_id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理登录日志失败");
    sqlx::query("DELETE FROM sys_memberships WHERE user_id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理成员归属失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
    sqlx::query("DELETE FROM sys_users WHERE id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理测试用户失败");
}

async fn count_workspace_notifications(
    connection: &mut sqlx::PgConnection,
    workspace_id: SnowflakeId,
) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sys_notifications WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(connection)
        .await
        .expect("统计通知数量失败")
}

async fn count_send_audits(connection: &mut sqlx::PgConnection, workspace_id: SnowflakeId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(connection)
    .await
    .expect("统计发送审计数量失败")
}

async fn count_workspace_todos(
    connection: &mut sqlx::PgConnection,
    workspace_id: SnowflakeId,
) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sys_todos WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(connection)
        .await
        .expect("统计待办数量失败")
}

/// 统一发送与站内通知端到端集成测试，默认忽略：
/// `DATABASE_URL=postgres://lemon:lemon@wslpc:5432/lingsense REDIS_URL=... NATS_URL=... \
///  cargo test -p lingsense-api --test realtime real_unified_send -- --ignored`
#[tokio::test]
#[ignore = "需要本地 PostgreSQL、Redis 与 NATS"]
async fn real_unified_send_pushes_notify_created_and_serves_notification_api() {
    let database_url = env_or(
        "DATABASE_URL",
        "postgres://lemon:lemon@localhost:5432/lingsense",
    );
    let redis_url = env_or("REDIS_URL", "redis://:123123@localhost:6379");
    let nats_url = env_or("NATS_URL", "nats://lemon:lemon@localhost:4222");
    let database = lingsense_store::Database::connect(&database_url, 8, ids())
        .await
        .expect("连接 PostgreSQL 失败");
    database.migrate().await.expect("数据库迁移失败");
    let mut connection = sqlx::PgConnection::connect(&database_url)
        .await
        .expect("直连 PostgreSQL 失败");
    let redis = lingsense_store::RedisOps::connect(&redis_url)
        .await
        .expect("连接 Redis 失败");
    let nats = lingsense_mq::Nats::connect(&nats_url, "LINGSENSE_RUNS")
        .await
        .expect("连接 NATS 失败");

    let sessions = Arc::new(lingsense_auth::RedisSessionStore::new(redis.clone()));
    let settings = lingsense_auth::AuthSettings {
        session_ttl_seconds: 3_600,
        remember_ttl_seconds: 3_600,
        login_max_failures: 100,
        login_failure_window_seconds: 60,
    };
    let auth: Arc<dyn AuthService> = Arc::new(lingsense_auth::DefaultAuthService::new(
        database.clone(),
        sessions,
        settings,
    ));

    // 独立测试工作区：隔离全员发送的收件人快照与审计记录。
    let workspace_id = ids().next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, 'notify-e2e-test')")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    let sender_id = ids().next_id();
    let alice_id = ids().next_id();
    let bob_id = ids().next_id();
    let offline_id = ids().next_id();
    let disabled_id = ids().next_id();
    let outsider_id = ids().next_id();
    let password = "Notify#12345";
    let password_hash = lingsense_auth::hash_password(password).expect("哈希密码失败");
    let user_specs = [
        (sender_id, "active", true, true),
        (alice_id, "active", true, false),
        (bob_id, "active", true, false),
        (offline_id, "active", true, false),
        (disabled_id, "disabled", true, false),
        (outsider_id, "active", false, false),
    ];
    let mut user_ids = Vec::new();
    for (user_id, status, in_test_workspace, super_admin) in user_specs {
        sqlx::query(
            "INSERT INTO sys_users (id, username, nickname, password_hash, status, is_super_admin)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(user_id.as_i64())
        .bind(format!("notify_{}", user_id.as_i64()))
        .bind("通知端到端测试用户")
        .bind(&password_hash)
        .bind(status)
        .bind(super_admin)
        .execute(&mut connection)
        .await
        .expect("创建测试用户失败");
        let membership_workspace = if in_test_workspace {
            workspace_id
        } else {
            lingsense_store::WorkspaceScope::bootstrap().workspace_id()
        };
        sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
            .bind(membership_workspace.as_i64())
            .bind(user_id.as_i64())
            .execute(&mut connection)
            .await
            .expect("创建测试成员归属失败");
        user_ids.push(user_id);
    }
    let (sender_principal, sender_token) = login_in_workspace(
        &auth,
        &format!("notify_{}", sender_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (alice_principal, alice_token) = login_in_workspace(
        &auth,
        &format!("notify_{}", alice_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (bob_principal, bob_token) = login_in_workspace(
        &auth,
        &format!("notify_{}", bob_id.as_i64()),
        password,
        workspace_id,
    )
    .await;
    let (offline_principal, offline_token) = login_in_workspace(
        &auth,
        &format!("notify_{}", offline_id.as_i64()),
        password,
        workspace_id,
    )
    .await;

    // 真实实时网关 + 通知 / 消息服务（事务提交后推送对应信号）。
    let redis_backend: Arc<dyn EventBackend> = Arc::new(
        lingsense_api::realtime::backend::RedisNatsBackend::new(redis.clone(), nats.clone()),
    );
    let flaky_backend = Arc::new(FlakyBackend::new(redis_backend));
    let gateway = Arc::new(RealtimeGateway::new(
        auth.clone(),
        ids(),
        RealtimeOptions::default(),
        Arc::new(lingsense_api::realtime::ticket::RedisTicketStore::new(
            redis.clone(),
        )),
        flaky_backend.clone(),
    ));
    let fanout = realtime::spawn_fanout_listener(gateway.clone(), nats.clone())
        .await
        .expect("启动扇出监听失败");
    let messages = Arc::new(
        MessageService::new(database.clone())
            .with_notifier(Arc::new(RealtimeMessageNotifier::new(gateway.clone()))),
    );
    let notifications = Arc::new(
        NotificationService::new(database.clone())
            .with_notifier(Arc::new(RealtimeNotificationNotifier::new(gateway.clone()))),
    );
    let todos = Arc::new(
        TodoService::new(database.clone())
            .with_notifier(Arc::new(RealtimeTodoNotifier::new(gateway.clone()))),
    );
    let inbox = Arc::new(UnifiedSendService::from_services(
        database.clone(),
        messages.clone(),
        notifications.clone(),
        todos.clone(),
    ));
    let router = full_router_with_messages(
        gateway.clone(),
        auth.clone(),
        messages.clone(),
        notifications.clone(),
        todos.clone(),
        inbox,
    );
    let addr = spawn_server(router.clone()).await;

    // Alice 在线订阅个人主题；初始事件流为空。
    let mut alice_ws = connect_client(addr, &router, &alice_token, None).await;
    let reply = subscribe(&mut alice_ws, "alice-sub", "sys.user", None).await;
    assert_eq!(reply["ok"], true);
    assert!(reply["data"]["cursor"].is_null(), "新用户事件流应为空");

    // 无发送权限的成员：统一发送与成员选择均返回 403，且带缺失权限码。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&alice_token),
        json!({
            "kind": "notification",
            "recipients": "all",
            "title": "越权通知",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error_code"], "forbidden");
    assert_eq!(body["details"]["tool"], "sys_message_send");
    let (status, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/recipients",
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["details"]["tool"], "sys_message_send");

    // 启用成员选择：按用户 ID 升序，仅包含启用成员，不含停用与跨工作区用户。
    let (status, body) = request_json(
        &router,
        "GET",
        "/api/v1/messages/recipients",
        Some(&sender_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let options = body["data"].as_array().expect("成员选项应为数组");
    let option_ids: Vec<i64> = options
        .iter()
        .map(|option| {
            option["id"]
                .as_str()
                .expect("成员 ID")
                .parse::<i64>()
                .expect("成员 ID 应为数字")
        })
        .collect();
    let mut expected_active = vec![
        sender_id.as_i64(),
        alice_id.as_i64(),
        bob_id.as_i64(),
        offline_id.as_i64(),
    ];
    expected_active.sort();
    assert_eq!(option_ids, expected_active);
    assert!(
        options.iter().all(|option| option["username"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
            && option["nickname"].as_str().is_some()),
        "成员选项应包含用户名与昵称"
    );

    // 全员发送通知：4 个启用且属于当前工作区的成员落库并各收到一条 notify.created。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "notification",
            "recipients": "all",
            "title": "全员通知",
            "content": "全员通知正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 200);
    assert_eq!(body["data"]["kind"], "notification");
    assert_eq!(body["data"]["recipientCount"], 4);
    let all_ids: Vec<String> = body["data"]["ids"]
        .as_array()
        .expect("通知 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("通知 ID 字符串").to_owned())
        .collect();
    assert_eq!(all_ids.len(), 4);

    let alice_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到 notify.created");
    assert_eq!(alice_frame["type"], "event");
    assert_eq!(alice_frame["topic"], "sys.user");
    let alice_cursor_all = alice_frame["cursor"].as_str().expect("游标").to_owned();
    assert!(parse_cursor(&alice_cursor_all).is_some());
    assert_eq!(alice_frame["event"]["type"], "notify.created");
    assert_eq!(alice_frame["event"]["resource"]["kind"], "notification");
    assert!(alice_frame["event"]["ts"].as_i64().unwrap_or_default() > 0);
    assert!(
        alice_frame["event"].get("data").is_none(),
        "notify.created 信号不得携带正文负载"
    );
    let alice_notification_id = alice_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID")
        .to_owned();
    assert!(all_ids.contains(&alice_notification_id));

    // 个人通知接口与数据库均按收件人可见；停用与跨工作区用户没有记录。
    for token in [&alice_token, &bob_token, &offline_token] {
        let (status, body) =
            request_json(&router, "GET", "/api/v1/notifications", Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["total"], 1);
        let item = &body["data"]["items"][0];
        assert_eq!(item["title"], "全员通知");
        assert_eq!(item["content"], "全员通知正文");
        assert_eq!(item["level"], "info");
        assert!(item["readAt"].is_null());
        assert!(item["createdAt"].as_i64().unwrap_or_default() > 0);
        let item_id = item["id"].as_str().expect("通知 ID");
        assert!(all_ids.iter().any(|id| id == item_id));
    }
    let sender_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_notifications WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(sender_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询发送者通知数量失败");
    assert_eq!(sender_count, 1, "全员发送应包含启用中的发送者本人");
    for user in [disabled_id, outsider_id] {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_notifications WHERE workspace_id = $1 AND recipient_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(user.as_i64())
        .fetch_one(&mut connection)
        .await
        .expect("查询收件人通知数量失败");
        assert_eq!(count, 0, "停用或跨工作区用户不应收到通知");
    }
    let sender_rows: Vec<i64> = sqlx::query_scalar(
        "SELECT sender_id FROM sys_notifications WHERE workspace_id = $1 AND title = '全员通知'",
    )
    .bind(workspace_id.as_i64())
    .fetch_all(&mut connection)
    .await
    .expect("查询发送者失败");
    assert_eq!(sender_rows.len(), 4);
    assert!(sender_rows.iter().all(|id| *id == sender_id.as_i64()));

    // 发送审计：记录发送者、类别、范围、投递人数、标题与结果，不含正文。
    let (actor, target, detail): (String, Option<String>, Value) = sqlx::query_as(
        "SELECT actor, target, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入发送审计");
    assert_eq!(actor, format!("user:{sender_id}"));
    assert_eq!(target.as_deref(), Some("notification:全员通知"));
    assert_eq!(detail["kind"], "notification");
    assert_eq!(detail["scope"], "all");
    assert_eq!(detail["recipientCount"], 4);
    assert_eq!(detail["title"], "全员通知");
    assert_eq!(detail["result"], "success");
    assert!(detail.get("content").is_none(), "审计明细不得包含正文");
    assert_eq!(count_send_audits(&mut connection, workspace_id).await, 1);

    // Bob 离线：通过个人接口查看未读、单条已读，并验证不能操作他人通知。
    let (status, body) = request_json(
        &router,
        "GET",
        "/api/v1/notifications/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["unreadCount"], 1);
    let (_, bob_list) =
        request_json(&router, "GET", "/api/v1/notifications", Some(&bob_token)).await;
    assert_eq!(bob_list["data"]["total"], 1);
    let bob_all_notification_id = bob_list["data"]["items"][0]["id"]
        .as_str()
        .expect("bob 通知 ID")
        .to_owned();
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/notifications/{bob_all_notification_id}/read"),
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["id"], bob_all_notification_id);
    let bob_read_at = body["data"]["readAt"].as_i64().expect("已读时间");
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/notifications/{bob_all_notification_id}/read"),
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["readAt"], bob_read_at, "重复标记应幂等");
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/notifications/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 0);
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/notifications/{bob_all_notification_id}/read"),
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found", "标记他人通知按不存在处理");

    // Bob 从历史起点带游标重连：补发离线期间的全员通知信号。
    let mut bob_ws = connect_client(addr, &router, &bob_token, None).await;
    let reply = subscribe(&mut bob_ws, "bob-backfill", "sys.user", Some("0-0")).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    let bob_frame = bob_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("bob 应收到补发的全员通知信号");
    let bob_cursor_all = bob_frame["cursor"].as_str().expect("游标").to_owned();
    assert!(parse_cursor(&bob_cursor_all).is_some());
    assert_eq!(bob_frame["event"]["type"], "notify.created");
    assert_eq!(
        bob_frame["event"]["resource"]["id"],
        bob_all_notification_id
    );
    assert!(bob_frame["event"].get("data").is_none());
    drop(bob_ws);
    wait_until(
        || gateway.local_connection_count() == 1,
        Duration::from_secs(3),
        "bob 旧连接注销",
    )
    .await;

    // 定向发送通知：重复用户 ID 去重；只有 alice/bob 落库并收到信号。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "notification",
            "recipients": [
                bob_id.to_string(),
                alice_id.to_string(),
                bob_id.to_string()
            ],
            "title": "定向通知",
            "content": "定向正文",
            "level": "warning"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["kind"], "notification");
    assert_eq!(body["data"]["recipientCount"], 2);
    let targeted_ids: Vec<String> = body["data"]["ids"]
        .as_array()
        .expect("通知 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("通知 ID 字符串").to_owned())
        .collect();
    assert_eq!(targeted_ids.len(), 2);

    let alice_target_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到定向通知信号");
    let alice_cursor_target = alice_target_frame["cursor"].as_str().expect("游标");
    assert!(
        parse_cursor(alice_cursor_target) > parse_cursor(&alice_cursor_all),
        "同一用户的事件游标应单调递增"
    );
    assert_eq!(alice_target_frame["event"]["type"], "notify.created");
    assert_eq!(
        alice_target_frame["event"]["resource"]["kind"],
        "notification"
    );
    let alice_target_id = alice_target_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID");
    assert!(targeted_ids.iter().any(|id| id == alice_target_id));
    assert!(alice_target_frame["event"].get("data").is_none());

    let (_, bob_list) =
        request_json(&router, "GET", "/api/v1/notifications", Some(&bob_token)).await;
    assert_eq!(bob_list["data"]["total"], 2);
    let bob_target_item = &bob_list["data"]["items"][0];
    assert_eq!(bob_target_item["title"], "定向通知");
    assert_eq!(bob_target_item["content"], "定向正文");
    assert_eq!(bob_target_item["level"], "warning");
    let bob_target_notification_id = bob_target_item["id"].as_str().expect("bob 定向通知 ID");
    assert!(
        targeted_ids
            .iter()
            .any(|id| id == bob_target_notification_id)
    );
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/notifications/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 1);
    let sender_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_notifications WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(sender_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询发送者通知数量失败");
    assert_eq!(sender_count, 1, "定向通知不应投递给未指定的发送者");
    let offline_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_notifications WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(offline_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询离线用户通知数量失败");
    assert_eq!(offline_count, 1, "定向通知不应投递给未指定的离线用户");

    // Bob 带上次游标重连：只补发定向通知，不重复补发全员通知。
    let mut bob_ws = connect_client(addr, &router, &bob_token, None).await;
    let reply = subscribe(&mut bob_ws, "bob-resume", "sys.user", Some(&bob_cursor_all)).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["data"]["windowExpired"], false);
    assert_eq!(reply["data"]["cursor"], bob_cursor_all);
    let bob_target_frame = bob_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("bob 应收到补发的定向通知信号");
    let bob_cursor_target = bob_target_frame["cursor"].as_str().expect("游标");
    assert!(
        parse_cursor(bob_cursor_target) > parse_cursor(&bob_cursor_all),
        "重连续传游标应前进"
    );
    assert_eq!(bob_target_frame["event"]["type"], "notify.created");
    assert_eq!(
        bob_target_frame["event"]["resource"]["id"],
        bob_target_notification_id
    );
    assert!(bob_target_frame["event"].get("data").is_none());
    bob_ws.expect_no_frame(Duration::from_millis(300)).await;
    drop(bob_ws);

    // Bob 全部标记已读。
    let (status, body) = request_json(
        &router,
        "POST",
        "/api/v1/notifications/read-all",
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["updated"], 1);
    let (_, body) = request_json(
        &router,
        "GET",
        "/api/v1/notifications/unread-count",
        Some(&bob_token),
    )
    .await;
    assert_eq!(body["data"]["unreadCount"], 0);

    // 统一发送接口的“消息”类别复用现有站内消息服务：落库、推送 message.created 与个人消息接口一致。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "message",
            "recipients": [alice_id.to_string()],
            "title": "站内消息",
            "content": "消息正文",
            "level": "success"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["kind"], "message");
    assert_eq!(body["data"]["recipientCount"], 1);
    let message_id = body["data"]["ids"][0].as_str().expect("消息 ID").to_owned();
    let alice_message_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到 message.created");
    assert_eq!(alice_message_frame["event"]["type"], "message.created");
    assert_eq!(alice_message_frame["event"]["resource"]["kind"], "message");
    assert_eq!(alice_message_frame["event"]["resource"]["id"], message_id);
    assert!(alice_message_frame["event"].get("data").is_none());
    let (_, alice_messages) =
        request_json(&router, "GET", "/api/v1/messages", Some(&alice_token)).await;
    assert_eq!(alice_messages["data"]["total"], 1);
    assert_eq!(alice_messages["data"]["items"][0]["title"], "站内消息");
    assert_eq!(alice_messages["data"]["items"][0]["level"], "success");

    // 统一发送的“消息”类别也支持全员发送：4 位启用成员落库并各收到 message.created。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "message",
            "recipients": "all",
            "title": "全员消息",
            "content": "全员消息正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["kind"], "message");
    assert_eq!(body["data"]["recipientCount"], 4);
    let all_message_ids: Vec<String> = body["data"]["ids"]
        .as_array()
        .expect("消息 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("消息 ID 字符串").to_owned())
        .collect();
    assert_eq!(all_message_ids.len(), 4);
    let alice_message_all_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到全员消息 message.created");
    assert_eq!(alice_message_all_frame["event"]["type"], "message.created");
    assert_eq!(
        alice_message_all_frame["event"]["resource"]["kind"],
        "message"
    );
    let alice_message_all_id = alice_message_all_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID");
    assert!(all_message_ids.iter().any(|id| id == alice_message_all_id));
    assert!(alice_message_all_frame["event"].get("data").is_none());
    let (_, alice_messages) =
        request_json(&router, "GET", "/api/v1/messages", Some(&alice_token)).await;
    assert_eq!(alice_messages["data"]["total"], 2);
    let (_, bob_messages) =
        request_json(&router, "GET", "/api/v1/messages", Some(&bob_token)).await;
    assert_eq!(
        bob_messages["data"]["total"], 1,
        "全员消息应投递给未指定的启用成员"
    );
    assert_eq!(bob_messages["data"]["items"][0]["title"], "全员消息");
    assert_eq!(
        count_send_audits(&mut connection, workspace_id).await,
        4,
        "全员通知、定向通知、定向站内消息与全员站内消息各写一条发送审计"
    );

    // 非法收件人、非法级别与未知类别整批失败：无落库、无审计、无信号。
    let notifications_before = count_workspace_notifications(&mut connection, workspace_id).await;
    assert_eq!(notifications_before, 6);
    let audits_before = count_send_audits(&mut connection, workspace_id).await;
    let invalid_payloads = [
        json!({
            "kind": "notification",
            "recipients": [alice_id.to_string(), disabled_id.to_string()],
            "title": "失败通知",
            "content": "正文"
        }),
        json!({
            "kind": "notification",
            "recipients": [alice_id.to_string(), outsider_id.to_string()],
            "title": "失败通知",
            "content": "正文"
        }),
        json!({
            "kind": "notification",
            "recipients": "all",
            "title": "失败通知",
            "content": "正文",
            "level": "fatal"
        }),
        json!({
            "kind": "bogus",
            "recipients": "all",
            "title": "失败通知",
            "content": "正文"
        }),
    ];
    for payload in invalid_payloads {
        let (status, body) = request_json_body(
            &router,
            "POST",
            "/api/v1/messages/send",
            Some(&sender_token),
            payload.clone(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "非法发送应返回 400：{payload} -> {body}"
        );
        assert_eq!(body["error_code"], "invalid_arguments");
    }
    assert_eq!(
        count_workspace_notifications(&mut connection, workspace_id).await,
        notifications_before,
        "失败发送不得留下任何通知"
    );
    assert_eq!(
        count_send_audits(&mut connection, workspace_id).await,
        audits_before,
        "失败发送不得写入成功审计"
    );
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;

    // 模拟数据库写入失败：触发器中止插入，整批回滚且不产生信号与审计。
    sqlx::raw_sql(
        "DROP TRIGGER IF EXISTS lingsense_test_fail_notification_insert_trigger ON sys_notifications;
         DROP FUNCTION IF EXISTS lingsense_test_fail_notification_insert();
         CREATE FUNCTION lingsense_test_fail_notification_insert() RETURNS trigger AS $$
         BEGIN
             IF NEW.title = '__force_fail__' THEN
                 RAISE EXCEPTION 'simulated notification insert failure';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql;
         CREATE TRIGGER lingsense_test_fail_notification_insert_trigger
         BEFORE INSERT ON sys_notifications
         FOR EACH ROW EXECUTE FUNCTION lingsense_test_fail_notification_insert();",
    )
    .execute(&mut connection)
    .await
    .expect("创建测试触发器失败");
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "notification",
            "recipients": "all",
            "title": "__force_fail__",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(body["error_code"], "internal");
    assert_eq!(
        count_workspace_notifications(&mut connection, workspace_id).await,
        notifications_before,
        "写入失败不得留下部分通知"
    );
    assert_eq!(
        count_send_audits(&mut connection, workspace_id).await,
        audits_before,
        "写入失败不得写入成功审计"
    );
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    sqlx::raw_sql(
        "DROP TRIGGER IF EXISTS lingsense_test_fail_notification_insert_trigger ON sys_notifications;
         DROP FUNCTION IF EXISTS lingsense_test_fail_notification_insert();",
    )
    .execute(&mut connection)
    .await
    .expect("清理测试触发器失败");

    // 实时扇出失败：通知仍成功落库，接口仍返回成功，仅缺少实时帧。
    flaky_backend.set_fail_publish(true);
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "notification",
            "recipients": [alice_id.to_string()],
            "title": "发布失败通知",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "NATS 扇出失败不应让发送失败：{body}"
    );
    assert_eq!(body["data"]["recipientCount"], 1);
    let (_, alice_list) =
        request_json(&router, "GET", "/api/v1/notifications", Some(&alice_token)).await;
    assert_eq!(alice_list["data"]["total"], 3);
    assert_eq!(alice_list["data"]["items"][0]["title"], "发布失败通知");
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    flaky_backend.set_fail_publish(false);

    // 实时事件流追加失败：通知仍成功落库，接口仍返回成功，仅缺少实时帧。
    flaky_backend.set_fail_append(true);
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "notification",
            "recipients": [alice_id.to_string()],
            "title": "追加失败通知",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "事件流追加失败不应让发送失败：{body}"
    );
    assert_eq!(body["data"]["recipientCount"], 1);
    let (_, alice_list) =
        request_json(&router, "GET", "/api/v1/notifications", Some(&alice_token)).await;
    assert_eq!(alice_list["data"]["total"], 4);
    assert_eq!(alice_list["data"]["items"][0]["title"], "追加失败通知");
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    flaky_backend.set_fail_append(false);

    // 统一发送接口的“待办”类别：无发送权限的成员仍返回 403 且带缺失权限码。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&alice_token),
        json!({
            "kind": "todo",
            "recipients": "all",
            "title": "越权待办",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error_code"], "forbidden");
    assert_eq!(body["details"]["tool"], "sys_message_send");

    // 全员待办：4 个启用且属于当前工作区的成员落库并各收到一条 todo.created。
    let audits_before_todo = count_send_audits(&mut connection, workspace_id).await;
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "todo",
            "recipients": "all",
            "title": "全员待办",
            "content": "全员待办正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["kind"], "todo");
    assert_eq!(body["data"]["recipientCount"], 4);
    let all_todo_ids: Vec<String> = body["data"]["ids"]
        .as_array()
        .expect("待办 ID 数组")
        .iter()
        .map(|value| value.as_str().expect("待办 ID 字符串").to_owned())
        .collect();
    assert_eq!(all_todo_ids.len(), 4);

    let alice_todo_all_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到 todo.created");
    assert_eq!(alice_todo_all_frame["type"], "event");
    assert_eq!(alice_todo_all_frame["topic"], "sys.user");
    let alice_cursor_todo_all = alice_todo_all_frame["cursor"]
        .as_str()
        .expect("游标")
        .to_owned();
    assert!(
        parse_cursor(&alice_cursor_todo_all)
            > parse_cursor(
                alice_message_all_frame["cursor"]
                    .as_str()
                    .expect("上一条游标")
            ),
        "todo.created 游标应沿用同一事件流并单调递增"
    );
    assert_eq!(alice_todo_all_frame["event"]["type"], "todo.created");
    assert_eq!(alice_todo_all_frame["event"]["resource"]["kind"], "todo");
    assert!(
        alice_todo_all_frame["event"]["ts"]
            .as_i64()
            .unwrap_or_default()
            > 0
    );
    assert!(
        alice_todo_all_frame["event"].get("data").is_none(),
        "todo.created 信号不得携带正文负载"
    );
    let alice_todo_all_id = alice_todo_all_frame["event"]["resource"]["id"]
        .as_str()
        .expect("资源 ID")
        .to_owned();
    assert!(all_todo_ids.contains(&alice_todo_all_id));

    // 全员待办落库到每位启用成员；个人待办接口与未完成数只对本人可见。
    for token in [&alice_token, &bob_token, &offline_token] {
        let (status, body) = request_json(&router, "GET", "/api/v1/todos", Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["total"], 1);
        let item = &body["data"]["items"][0];
        assert_eq!(item["title"], "全员待办");
        assert_eq!(item["content"], "全员待办正文");
        assert_eq!(item["level"], "info");
        assert!(item["readAt"].is_null());
        assert!(item["completedAt"].is_null());
        assert!(item["createdAt"].as_i64().unwrap_or_default() > 0);
        let (_, open) = request_json(&router, "GET", "/api/v1/todos/open-count", Some(token)).await;
        assert_eq!(open["data"]["openCount"], 1);
    }
    for user in [disabled_id, outsider_id] {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_todos WHERE workspace_id = $1 AND recipient_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(user.as_i64())
        .fetch_one(&mut connection)
        .await
        .expect("查询收件人待办数量失败");
        assert_eq!(count, 0, "停用或跨工作区用户不应收到待办");
    }
    let sender_todo_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_todos WHERE workspace_id = $1 AND recipient_id = $2",
    )
    .bind(workspace_id.as_i64())
    .bind(sender_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("查询发送者待办数量失败");
    assert_eq!(sender_todo_count, 1, "全员发送应包含启用中的发送者本人");

    // 定向待办：重复收件人去重，只投递给指定收件人，并沿用同一事件流推进游标。
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "todo",
            "recipients": [alice_id.to_string(), alice_id.to_string()],
            "title": "定向待办",
            "content": "定向待办正文",
            "level": "warning"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["kind"], "todo");
    assert_eq!(body["data"]["recipientCount"], 1, "重复收件人应去重");
    let targeted_todo_id = body["data"]["ids"][0].as_str().expect("待办 ID").to_owned();

    let alice_todo_target_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到定向待办 todo.created");
    let alice_cursor_todo_target = alice_todo_target_frame["cursor"]
        .as_str()
        .expect("游标")
        .to_owned();
    assert!(
        parse_cursor(&alice_cursor_todo_target) > parse_cursor(&alice_cursor_todo_all),
        "同一用户的事件游标应单调递增"
    );
    assert_eq!(alice_todo_target_frame["event"]["type"], "todo.created");
    assert_eq!(alice_todo_target_frame["event"]["resource"]["kind"], "todo");
    assert_eq!(
        alice_todo_target_frame["event"]["resource"]["id"],
        targeted_todo_id
    );
    assert!(alice_todo_target_frame["event"].get("data").is_none());

    let (_, alice_todos) = request_json(&router, "GET", "/api/v1/todos", Some(&alice_token)).await;
    assert_eq!(alice_todos["data"]["total"], 2);
    assert_eq!(alice_todos["data"]["items"][0]["title"], "定向待办");
    assert_eq!(alice_todos["data"]["items"][0]["level"], "warning");
    assert_eq!(alice_todos["data"]["items"][1]["title"], "全员待办");
    let (_, open) = request_json(
        &router,
        "GET",
        "/api/v1/todos/open-count",
        Some(&alice_token),
    )
    .await;
    assert_eq!(open["data"]["openCount"], 2);
    let (_, bob_todos) = request_json(&router, "GET", "/api/v1/todos", Some(&bob_token)).await;
    assert_eq!(
        bob_todos["data"]["total"], 1,
        "定向待办不应投递给未指定的用户"
    );

    // 完成待办：写 completedAt 并在 readAt 为空时补写，扇出 todo.completed。
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/todos/{targeted_todo_id}/complete"),
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["id"], targeted_todo_id);
    let completed_at = body["data"]["completedAt"].as_i64().expect("完成时间");
    let read_at = body["data"]["readAt"].as_i64().expect("已读时间");
    assert!(completed_at > 0 && read_at > 0);

    let alice_todo_completed_frame = alice_ws
        .recv_text(Duration::from_secs(3))
        .await
        .expect("alice 应收到 todo.completed");
    let alice_cursor_todo_completed = alice_todo_completed_frame["cursor"]
        .as_str()
        .expect("游标")
        .to_owned();
    assert!(
        parse_cursor(&alice_cursor_todo_completed) > parse_cursor(&alice_cursor_todo_target),
        "完成信号应沿用同一事件流并推进游标"
    );
    assert_eq!(
        alice_todo_completed_frame["event"]["type"],
        "todo.completed"
    );
    assert_eq!(
        alice_todo_completed_frame["event"]["resource"]["kind"],
        "todo"
    );
    assert_eq!(
        alice_todo_completed_frame["event"]["resource"]["id"],
        targeted_todo_id
    );
    assert!(alice_todo_completed_frame["event"].get("data").is_none());

    // 重复完成幂等返回原值，且不产生重复信号。
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/todos/{targeted_todo_id}/complete"),
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["completedAt"], completed_at);
    assert_eq!(body["data"]["readAt"], read_at);
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;

    // 完成后的未完成数、筛选与条目字段。
    let (_, open) = request_json(
        &router,
        "GET",
        "/api/v1/todos/open-count",
        Some(&alice_token),
    )
    .await;
    assert_eq!(open["data"]["openCount"], 1);
    let (_, open_items) = request_json(
        &router,
        "GET",
        "/api/v1/todos?completed=false",
        Some(&alice_token),
    )
    .await;
    assert_eq!(
        open_items["data"]["total"], 1,
        "completed=false 仅返回未完成"
    );
    assert_eq!(open_items["data"]["items"][0]["title"], "全员待办");
    let (_, done_items) = request_json(
        &router,
        "GET",
        "/api/v1/todos?completed=true",
        Some(&alice_token),
    )
    .await;
    assert_eq!(
        done_items["data"]["total"], 1,
        "completed=true 仅返回已完成"
    );
    assert_eq!(done_items["data"]["items"][0]["id"], targeted_todo_id);
    assert_eq!(done_items["data"]["items"][0]["completedAt"], completed_at);
    assert_eq!(done_items["data"]["items"][0]["readAt"], read_at);

    // 他人待办与非法筛选：跨用户按不存在处理，非法 completed 返回 400。
    let (status, body) = request_json(
        &router,
        "POST",
        &format!("/api/v1/todos/{targeted_todo_id}/complete"),
        Some(&bob_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error_code"], "not_found", "完成他人待办按不存在处理");
    let (status, body) = request_json(
        &router,
        "GET",
        "/api/v1/todos?completed=maybe",
        Some(&alice_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(body["details"]["field"], "completed");

    // 发送审计：全员与定向待办各写一条，明细含类别、范围、人数、标题与结果，不含正文。
    let (actor, target, detail): (String, Option<String>, Value) = sqlx::query_as(
        "SELECT actor, target, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND target = 'todo:定向待办'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入定向待办发送审计");
    assert_eq!(actor, format!("user:{sender_id}"));
    assert_eq!(target.as_deref(), Some("todo:定向待办"));
    assert_eq!(detail["kind"], "todo");
    assert_eq!(detail["scope"], "users");
    assert_eq!(detail["targetCount"], 1);
    assert_eq!(detail["recipientCount"], 1);
    assert_eq!(detail["result"], "success");
    assert!(detail.get("content").is_none(), "审计明细不得包含正文");
    let (target, detail): (Option<String>, Value) = sqlx::query_as(
        "SELECT target, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND target = 'todo:全员待办'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入全员待办发送审计");
    assert_eq!(target.as_deref(), Some("todo:全员待办"));
    assert_eq!(detail["kind"], "todo");
    assert_eq!(detail["scope"], "all");
    assert_eq!(detail["recipientCount"], 4);
    assert_eq!(detail["result"], "success");
    assert!(detail.get("content").is_none(), "审计明细不得包含正文");
    assert_eq!(
        count_send_audits(&mut connection, workspace_id).await,
        audits_before_todo + 2,
        "全员待办与定向待办各写一条发送审计"
    );

    // 非法收件人整批失败：无待办、无审计、无信号。
    let todos_before_invalid = count_workspace_todos(&mut connection, workspace_id).await;
    assert_eq!(todos_before_invalid, 5);
    let audits_before_invalid = count_send_audits(&mut connection, workspace_id).await;
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "todo",
            "recipients": [alice_id.to_string(), disabled_id.to_string()],
            "title": "失败待办",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error_code"], "invalid_arguments");
    assert_eq!(
        count_workspace_todos(&mut connection, workspace_id).await,
        todos_before_invalid,
        "失败批次不得留下任何待办"
    );
    assert_eq!(
        count_send_audits(&mut connection, workspace_id).await,
        audits_before_invalid,
        "失败批次不得写入成功审计"
    );
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;

    // 待办推送失败隔离：待办仍成功落库，接口仍返回成功，仅缺少实时帧。
    flaky_backend.set_fail_publish(true);
    let (status, body) = request_json_body(
        &router,
        "POST",
        "/api/v1/messages/send",
        Some(&sender_token),
        json!({
            "kind": "todo",
            "recipients": [alice_id.to_string()],
            "title": "发布失败待办",
            "content": "正文"
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "NATS 扇出失败不应让待办发送失败：{body}"
    );
    assert_eq!(body["data"]["kind"], "todo");
    assert_eq!(body["data"]["recipientCount"], 1);
    let (_, alice_todos) = request_json(&router, "GET", "/api/v1/todos", Some(&alice_token)).await;
    assert_eq!(alice_todos["data"]["total"], 3);
    assert_eq!(alice_todos["data"]["items"][0]["title"], "发布失败待办");
    let (_, open) = request_json(
        &router,
        "GET",
        "/api/v1/todos/open-count",
        Some(&alice_token),
    )
    .await;
    assert_eq!(open["data"]["openCount"], 2);
    alice_ws.expect_no_frame(Duration::from_millis(300)).await;
    flaky_backend.set_fail_publish(false);

    // 清理测试数据与资源。
    drop(alice_ws);
    fanout.abort();
    let _ = auth.logout(&sender_principal).await;
    let _ = auth.logout(&alice_principal).await;
    let _ = auth.logout(&bob_principal).await;
    let _ = auth.logout(&offline_principal).await;
    for user in [
        sender_id,
        alice_id,
        bob_id,
        offline_id,
        disabled_id,
        outsider_id,
    ] {
        let _ = redis
            .delete(&lingsense_api::realtime::backend::user_stream_key(user))
            .await;
    }
    let raw_user_ids: Vec<i64> = user_ids.iter().map(|id| id.as_i64()).collect();
    sqlx::query("DELETE FROM sys_notifications WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试通知失败");
    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试消息失败");
    sqlx::query("DELETE FROM sys_todos WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试待办失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_login_logs WHERE user_id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理登录日志失败");
    sqlx::query("DELETE FROM sys_memberships WHERE user_id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理成员归属失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut connection)
        .await
        .expect("清理测试工作区失败");
    sqlx::query("DELETE FROM sys_users WHERE id = ANY($1)")
        .bind(&raw_user_ids)
        .execute(&mut connection)
        .await
        .expect("清理测试用户失败");
}
