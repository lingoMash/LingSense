//! 连接票据：一次性、短时有效，绑定工作区、用户、会话与令牌哈希。
//!
//! 票据原值只交给客户端一次，Redis 键按 SHA-256 摘要保存；消费使用 GETDEL 原子完成，
//! 重放、过期、伪造或对应会话已失效的握手都会被拒绝。

use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use lingsense_auth::{Principal, Subject};
use lingsense_core::id::SnowflakeId;
use lingsense_store::{RedisOps, StoreError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 默认票据有效期（秒）。
pub const DEFAULT_TICKET_TTL_SECONDS: u64 = 30;
/// 票据键前缀。
const TICKET_KEY_PREFIX: &str = "lingsense:rt:ticket:";
/// 票据字符串最大长度（正常为 43 个 base64url 字符）。
const MAX_TICKET_CHARS: usize = 128;

/// 票据存储：一次性写入与原子消费。
#[async_trait]
pub trait TicketStore: Send + Sync {
    /// 仅当键不存在时写入并设置过期时间，返回是否写入成功。
    async fn put_once(&self, key: &str, value: &[u8], ttl_seconds: u64)
    -> Result<bool, StoreError>;

    /// 原子读取并删除；键不存在时返回 `None`。
    async fn take(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError>;
}

/// Redis 票据存储。
#[derive(Clone)]
pub struct RedisTicketStore {
    redis: RedisOps,
}

impl RedisTicketStore {
    /// 由 Redis 句柄构造。
    pub fn new(redis: RedisOps) -> Self {
        Self { redis }
    }
}

#[async_trait]
impl TicketStore for RedisTicketStore {
    async fn put_once(
        &self,
        key: &str,
        value: &[u8],
        ttl_seconds: u64,
    ) -> Result<bool, StoreError> {
        self.redis.set_bytes_nx(key, value, ttl_seconds).await
    }

    async fn take(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.redis.take_bytes(key).await
    }
}

/// 票据绑定的会话信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TicketRecord {
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 用户 ID。
    pub user_id: SnowflakeId,
    /// 会话 ID。
    pub session_id: SnowflakeId,
    /// 会话令牌哈希（用于握手时复核会话）。
    pub session_token_hash: String,
    /// 票据过期时间（毫秒时间戳）。
    pub expires_at_ms: i64,
}

/// 已签发的票据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedTicket {
    /// 票据原值。
    pub ticket: String,
    /// 过期时间（毫秒时间戳）。
    pub expires_at_ms: i64,
}

/// 票据服务错误。
#[derive(Debug, thiserror::Error)]
pub enum TicketError {
    /// 当前主体不是人类用户，无法建立个人实时连接。
    #[error("ticket subject must be a user session")]
    UnsupportedSubject,
    /// 票据存储不可用。
    #[error("ticket store unavailable")]
    Unavailable,
}

/// 票据服务：签发与一次性消费。
pub struct TicketService {
    store: Arc<dyn TicketStore>,
    ttl_seconds: u64,
}

impl TicketService {
    /// 由存储与有效期构造。
    pub fn new(store: Arc<dyn TicketStore>, ttl_seconds: u64) -> Self {
        Self {
            store,
            ttl_seconds: ttl_seconds.max(1),
        }
    }

    /// 票据有效期（秒）。
    pub fn ttl_seconds(&self) -> u64 {
        self.ttl_seconds
    }

    /// 为当前登录会话签发一次性票据。
    pub async fn issue(
        &self,
        principal: &Principal,
        now_ms: i64,
    ) -> Result<IssuedTicket, TicketError> {
        let Subject::User { id: user_id, .. } = principal.subject() else {
            return Err(TicketError::UnsupportedSubject);
        };
        let expires_at_ms = now_ms.saturating_add(
            i64::try_from(self.ttl_seconds.saturating_mul(1_000)).unwrap_or(i64::MAX),
        );
        let record = TicketRecord {
            workspace_id: principal.workspace_id(),
            user_id: *user_id,
            session_id: principal.session_id(),
            session_token_hash: principal.session_token_hash().to_owned(),
            expires_at_ms,
        };
        let payload = serde_json::to_vec(&record).map_err(|error| {
            tracing::error!(error = %error, "failed to encode realtime ticket");
            TicketError::Unavailable
        })?;
        // 32 字节随机值碰撞概率可忽略；极端碰撞时重试少量次数。
        for _ in 0..3 {
            let ticket = generate_ticket().map_err(|error| {
                tracing::error!(error = %error, "failed to generate realtime ticket");
                TicketError::Unavailable
            })?;
            let key = ticket_storage_key(&ticket);
            match self.store.put_once(&key, &payload, self.ttl_seconds).await {
                Ok(true) => {
                    return Ok(IssuedTicket {
                        ticket,
                        expires_at_ms,
                    });
                }
                Ok(false) => continue,
                Err(error) => {
                    tracing::error!(error = %error, "failed to store realtime ticket");
                    return Err(TicketError::Unavailable);
                }
            }
        }
        tracing::error!("failed to issue realtime ticket after repeated key collisions");
        Err(TicketError::Unavailable)
    }

    /// 原子消费票据；未知、已用、过期或载荷异常返回 `None`。
    pub async fn consume(
        &self,
        ticket: &str,
        now_ms: i64,
    ) -> Result<Option<TicketRecord>, TicketError> {
        if !valid_ticket_text(ticket) {
            return Ok(None);
        }
        let key = ticket_storage_key(ticket);
        let payload = match self.store.take(&key).await {
            Ok(payload) => payload,
            Err(error) => {
                tracing::error!(error = %error, "failed to consume realtime ticket");
                return Err(TicketError::Unavailable);
            }
        };
        let Some(payload) = payload else {
            return Ok(None);
        };
        let record: TicketRecord = match serde_json::from_slice(&payload) {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(error = %error, "ignoring malformed realtime ticket payload");
                return Ok(None);
            }
        };
        if record.expires_at_ms <= now_ms
            || record.workspace_id.as_i64() <= 0
            || record.user_id.as_i64() <= 0
            || record.session_id.as_i64() <= 0
            || record.session_token_hash.is_empty()
        {
            return Ok(None);
        }
        Ok(Some(record))
    }
}

/// 票据在存储层的键：SHA-256 摘要，避免原值落入键名与日志。
pub fn ticket_storage_key(ticket: &str) -> String {
    let digest = Sha256::digest(ticket.as_bytes());
    format!("{TICKET_KEY_PREFIX}{digest:x}")
}

/// 票据字符串只允许 base64url 字符且长度有界。
fn valid_ticket_text(ticket: &str) -> bool {
    !ticket.is_empty()
        && ticket.len() <= MAX_TICKET_CHARS
        && ticket
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// 生成 32 字节随机票据（base64url 无填充）。
fn generate_ticket() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use lingsense_auth::{ToolCodeSet, UserVisibility};

    use super::*;

    /// 内存票据存储替身：用时间戳模拟过期。
    #[derive(Default)]
    struct MemoryTicketStore {
        entries: Mutex<HashMap<String, (Vec<u8>, i64)>>,
        now_ms: Mutex<i64>,
        fail: Mutex<bool>,
    }

    impl MemoryTicketStore {
        fn set_now(&self, now_ms: i64) {
            *self.now_ms.lock().expect("锁未中毒") = now_ms;
        }

        fn seed(&self, key: &str, value: &[u8], expires_at_ms: i64) {
            self.entries
                .lock()
                .expect("锁未中毒")
                .insert(key.to_owned(), (value.to_vec(), expires_at_ms));
        }
    }

    #[async_trait]
    impl TicketStore for MemoryTicketStore {
        async fn put_once(
            &self,
            key: &str,
            value: &[u8],
            ttl_seconds: u64,
        ) -> Result<bool, StoreError> {
            if *self.fail.lock().expect("锁未中毒") {
                return Err(StoreError::Invalid("ticket store unavailable".to_owned()));
            }
            let now = *self.now_ms.lock().expect("锁未中毒");
            let mut entries = self.entries.lock().expect("锁未中毒");
            if entries.contains_key(key) {
                return Ok(false);
            }
            entries.insert(
                key.to_owned(),
                (
                    value.to_vec(),
                    now.saturating_add(i64::try_from(ttl_seconds).unwrap_or(i64::MAX) * 1_000),
                ),
            );
            Ok(true)
        }

        async fn take(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
            if *self.fail.lock().expect("锁未中毒") {
                return Err(StoreError::Invalid("ticket store unavailable".to_owned()));
            }
            let now = *self.now_ms.lock().expect("锁未中毒");
            let mut entries = self.entries.lock().expect("锁未中毒");
            match entries.remove(key) {
                Some((value, expires_at)) if expires_at > now => Ok(Some(value)),
                _ => Ok(None),
            }
        }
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
            SnowflakeId::from(99),
            "token-hash-1".to_owned(),
            i64::MAX,
        )
    }

    #[tokio::test]
    async fn issues_and_consumes_ticket_once() {
        let store = Arc::new(MemoryTicketStore::default());
        store.set_now(1_000);
        let service = TicketService::new(store.clone(), 30);
        assert_eq!(service.ttl_seconds(), 30);

        let issued = service.issue(&principal(), 1_000).await.expect("签发失败");
        assert_eq!(issued.expires_at_ms, 31_000);
        assert_eq!(
            issued.ticket.len(),
            43,
            "32 字节随机数为 43 个 base64url 字符"
        );
        assert!(
            valid_ticket_text(&issued.ticket),
            "票据字符集应为 base64url"
        );
        assert!(
            !ticket_storage_key(&issued.ticket).contains(&issued.ticket),
            "存储键不应包含票据原值"
        );

        let record = service
            .consume(&issued.ticket, 2_000)
            .await
            .expect("消费失败")
            .expect("首次消费应成功");
        assert_eq!(
            record,
            TicketRecord {
                workspace_id: SnowflakeId::from(1),
                user_id: SnowflakeId::from(7),
                session_id: SnowflakeId::from(99),
                session_token_hash: "token-hash-1".to_owned(),
                expires_at_ms: 31_000,
            }
        );
        assert!(
            service
                .consume(&issued.ticket, 2_000)
                .await
                .expect("二次消费不应报错")
                .is_none(),
            "重复使用应被拒绝"
        );
    }

    #[tokio::test]
    async fn rejects_forged_expired_and_malformed_tickets() {
        let store = Arc::new(MemoryTicketStore::default());
        store.set_now(1_000);
        let service = TicketService::new(store.clone(), 30);

        assert!(
            service
                .consume("forged-ticket", 1_000)
                .await
                .expect("查询不应报错")
                .is_none(),
            "伪造票据应被拒绝"
        );
        for invalid in ["", "has space", "slash/inside", &"a".repeat(129)] {
            assert!(
                service
                    .consume(invalid, 1_000)
                    .await
                    .expect("非法文本不应访问存储")
                    .is_none(),
                "非法票据文本应被拒绝：{invalid:?}"
            );
        }

        // 已过期的票据即使仍在存储中也必须拒绝。
        let expired = TicketRecord {
            workspace_id: SnowflakeId::from(1),
            user_id: SnowflakeId::from(7),
            session_id: SnowflakeId::from(99),
            session_token_hash: "token-hash-1".to_owned(),
            expires_at_ms: 5_000,
        };
        let ticket = "expired-ticket";
        store.seed(
            &ticket_storage_key(ticket),
            &serde_json::to_vec(&expired).expect("序列化过期票据"),
            10_000,
        );
        assert!(
            service
                .consume(ticket, 5_000)
                .await
                .expect("过期查询不应报错")
                .is_none(),
            "边界时刻应视为过期"
        );

        // 载荷损坏或绑定信息缺失同样拒绝。
        let broken = "broken-ticket";
        store.seed(&ticket_storage_key(broken), b"not-json", 10_000);
        assert!(
            service
                .consume(broken, 1_000)
                .await
                .expect("容错")
                .is_none()
        );
        let zero_ids = "zero-ticket";
        let record = TicketRecord {
            workspace_id: SnowflakeId::from(0),
            user_id: SnowflakeId::from(7),
            session_id: SnowflakeId::from(99),
            session_token_hash: "token-hash-1".to_owned(),
            expires_at_ms: 10_000,
        };
        store.seed(
            &ticket_storage_key(zero_ids),
            &serde_json::to_vec(&record).expect("序列化"),
            10_000,
        );
        assert!(
            service
                .consume(zero_ids, 1_000)
                .await
                .expect("容错")
                .is_none()
        );
    }

    #[tokio::test]
    async fn maps_store_failures_and_rejects_non_user_subjects() {
        let store = Arc::new(MemoryTicketStore::default());
        *store.fail.lock().expect("锁未中毒") = true;
        let service = TicketService::new(store.clone(), 30);
        assert!(matches!(
            service.issue(&principal(), 1_000).await,
            Err(TicketError::Unavailable)
        ));
        assert!(matches!(
            service.consume("some-ticket", 1_000).await,
            Err(TicketError::Unavailable)
        ));

        *store.fail.lock().expect("锁未中毒") = false;
        let api_key = Principal::new(
            Subject::ApiKey {
                id: SnowflakeId::from(3),
                name: "key".to_owned(),
                owner_user_id: SnowflakeId::from(7),
            },
            SnowflakeId::from(1),
            Vec::new(),
            Vec::new(),
            ToolCodeSet::empty(),
            UserVisibility::all(),
            false,
            None,
            1,
            SnowflakeId::from(99),
            "token-hash-1".to_owned(),
            i64::MAX,
        );
        assert!(matches!(
            service.issue(&api_key, 1_000).await,
            Err(TicketError::UnsupportedSubject)
        ));
    }

    #[tokio::test]
    async fn expires_ticket_after_ttl() {
        let store = Arc::new(MemoryTicketStore::default());
        store.set_now(1_000);
        let service = TicketService::new(store.clone(), 30);
        let issued = service.issue(&principal(), 1_000).await.expect("签发失败");
        store.set_now(issued.expires_at_ms + 1);
        assert!(
            service
                .consume(&issued.ticket, issued.expires_at_ms + 1)
                .await
                .expect("查询不应报错")
                .is_none(),
            "超过 TTL 的票据应失效"
        );
    }
}
