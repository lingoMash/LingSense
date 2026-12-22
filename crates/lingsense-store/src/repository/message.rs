//! 站内消息：事务内解析收件人并批量写入、个人分页查询、未读计数与已读标记。
//!
//! 所有查询都以构造时的 [`WorkspaceScope`] 为边界；个人查询额外限定
//! `recipient_id`，他人或不存在记录按不存在处理。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::message::SendMessageInput;
use lingsense_core::page::PageParams;

use super::Repository;
use super::recipients::{SendAuditMeta, SysRecipientOption, insert_send_audit, resolve_recipients};
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 消息实体，对应 `sys_messages`。
#[derive(Debug, Clone)]
pub struct SysMessage {
    /// 消息 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 发送者用户 ID；系统路径为空。
    pub sender_id: Option<SnowflakeId>,
    /// 收件人用户 ID。
    pub recipient_id: SnowflakeId,
    /// 标题。
    pub title: String,
    /// 正文。
    pub content: String,
    /// 级别：info / success / warning / error。
    pub level: String,
    /// 已读时间；未读为空。
    pub read_at: Option<DateTime<Utc>>,
    /// 创建人用户 ID。
    pub created_by: Option<SnowflakeId>,
    /// 创建时间（UTC）。
    pub created_at: DateTime<Utc>,
}

/// 单次发送结果：解析后的收件人顺序与消息 ID 一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysMessageSendResult {
    /// 按解析顺序排列的收件人 ID。
    pub recipients: Vec<SnowflakeId>,
    /// 与收件人顺序一一对应的消息 ID。
    pub message_ids: Vec<SnowflakeId>,
}

/// 单条消息标记已读结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysMessageReadResult {
    /// 消息 ID。
    pub id: SnowflakeId,
    /// 已读时间；重复标记返回原时间。
    pub read_at: DateTime<Utc>,
}

/// 站内消息数据访问。
pub struct SysMessageRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysMessageRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 在同一事务内解析收件人并批量写入消息。
    ///
    /// - 全员范围按当前工作区成员且账号启用快照，按用户 ID 升序排列；无启用用户时报错；
    /// - 指定用户逐个校验工作区归属与启用状态，任一不存在 / 非成员 / 已停用则整批失败；
    /// - 重复用户 ID 去重并保留首次出现顺序；
    /// - 任一校验或写入失败回滚事务，不留下部分记录。
    pub async fn send(
        &self,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
    ) -> Result<SysMessageSendResult, StoreError> {
        self.send_with_audit(sender_id, input, None).await
    }

    /// 在同一事务内解析收件人、批量写入消息并按需写发送审计。
    ///
    /// 收件人解析与校验口径与通知发送共用；传入审计元数据时审计事件与消息同事务提交，
    /// 任一校验或写入失败回滚事务，不留下部分记录或成功审计。
    pub async fn send_with_audit(
        &self,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: Option<&SendAuditMeta>,
    ) -> Result<SysMessageSendResult, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let recipients = resolve_recipients(&mut tx, workspace_id, &input.recipients).await?;
        let mut message_ids = Vec::with_capacity(recipients.len());
        for recipient_id in &recipients {
            let id = self.inner.ids().next_id();
            sqlx::query(
                "INSERT INTO sys_messages
                     (id, workspace_id, sender_id, recipient_id, title, content, level, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(id.as_i64())
            .bind(workspace_id.as_i64())
            .bind(sender_id.map(SnowflakeId::as_i64))
            .bind(recipient_id.as_i64())
            .bind(&input.title)
            .bind(&input.content)
            .bind(input.level.as_str())
            .bind(sender_id.map(SnowflakeId::as_i64))
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
            message_ids.push(id);
        }
        if let Some(meta) = audit {
            let audit_id = self.inner.ids().next_id();
            insert_send_audit(
                &mut tx,
                workspace_id,
                audit_id,
                meta,
                &input.recipients,
                recipients.len(),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(SysMessageSendResult {
            recipients,
            message_ids,
        })
    }

    /// 查询当前工作区启用成员的精简选项，按用户 ID 升序。
    ///
    /// 仅返回账号启用的成员，停用用户与跨工作区用户不出现。
    pub async fn list_active_recipients(&self) -> Result<Vec<SysRecipientOption>, StoreError> {
        let rows = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT user_account.id, user_account.username, user_account.nickname
             FROM sys_memberships AS membership
             JOIN sys_users AS user_account ON user_account.id = membership.user_id
             WHERE membership.workspace_id = $1
               AND user_account.status = 'active'
             ORDER BY user_account.id ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, username, nickname)| SysRecipientOption {
                id: SnowflakeId::from(id),
                username,
                nickname,
            })
            .collect())
    }

    /// 分页查询指定收件人的消息：按创建时间倒序、同时间按 ID 倒序。
    pub async fn list_for_recipient(
        &self,
        recipient_id: SnowflakeId,
        unread_only: bool,
        page: PageParams,
    ) -> Result<(Vec<SysMessage>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysMessageRow>(
            "SELECT id, workspace_id, sender_id, recipient_id, title, content, level,
                    read_at, created_by, created_at
             FROM sys_messages
             WHERE workspace_id = $1
               AND recipient_id = $2
               AND ($3::boolean = false OR read_at IS NULL)
             ORDER BY created_at DESC, id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(unread_only)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_messages
             WHERE workspace_id = $1
               AND recipient_id = $2
               AND ($3::boolean = false OR read_at IS NULL)",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(unread_only)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysMessage::from).collect(), total))
    }

    /// 查询指定收件人的未读消息数量。
    pub async fn unread_count_for_recipient(
        &self,
        recipient_id: SnowflakeId,
    ) -> Result<i64, StoreError> {
        let count = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_messages
             WHERE workspace_id = $1 AND recipient_id = $2 AND read_at IS NULL",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(recipient_id.as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(count)
    }

    /// 将指定收件人的单条消息标为已读；已读时幂等返回原已读时间。
    ///
    /// 消息不存在、属于他人或不属于当前工作区时返回 `None`。
    pub async fn mark_read(
        &self,
        recipient_id: SnowflakeId,
        message_id: SnowflakeId,
    ) -> Result<Option<SysMessageReadResult>, StoreError> {
        let row = sqlx::query_as::<_, (i64, Option<DateTime<Utc>>)>(
            "UPDATE sys_messages
             SET read_at = COALESCE(read_at, now())
             WHERE workspace_id = $1 AND recipient_id = $2 AND id = $3
             RETURNING id, read_at",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(recipient_id.as_i64())
        .bind(message_id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        let Some((id, read_at)) = row else {
            return Ok(None);
        };
        let read_at = read_at.ok_or_else(|| {
            StoreError::Conflict("message read timestamp was not persisted".to_owned())
        })?;
        Ok(Some(SysMessageReadResult {
            id: SnowflakeId::from(id),
            read_at,
        }))
    }

    /// 将指定收件人的全部未读消息标为已读，返回实际更新条数。
    pub async fn mark_all_read(&self, recipient_id: SnowflakeId) -> Result<u64, StoreError> {
        let result = sqlx::query(
            "UPDATE sys_messages
             SET read_at = now()
             WHERE workspace_id = $1 AND recipient_id = $2 AND read_at IS NULL",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(recipient_id.as_i64())
        .execute(self.inner.pool())
        .await?;
        Ok(result.rows_affected())
    }
}

/// `sys_messages` 行映射。
#[derive(sqlx::FromRow)]
struct SysMessageRow {
    id: i64,
    workspace_id: i64,
    sender_id: Option<i64>,
    recipient_id: i64,
    title: String,
    content: String,
    level: String,
    read_at: Option<DateTime<Utc>>,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
}

impl From<SysMessageRow> for SysMessage {
    fn from(row: SysMessageRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            sender_id: row.sender_id.map(SnowflakeId::from),
            recipient_id: SnowflakeId::from(row.recipient_id),
            title: row.title,
            content: row.content,
            level: row.level,
            read_at: row.read_at,
            created_by: row.created_by.map(SnowflakeId::from),
            created_at: row.created_at,
        }
    }
}
