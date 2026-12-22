//! 站内待办：事务内解析收件人与审计落库、个人分页筛选查询、未完成计数与完成标记。
//!
//! 所有查询都以构造时的 [`WorkspaceScope`] 为边界；个人查询额外限定
//! `recipient_id`，他人或不存在记录按不存在处理。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::message::SendMessageInput;
use lingsense_core::page::PageParams;

use super::Repository;
use super::recipients::{SendAuditMeta, insert_send_audit, resolve_recipients};
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 待办实体，对应 `sys_todos`。
#[derive(Debug, Clone)]
pub struct SysTodo {
    /// 待办 ID。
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
    /// 已读时间；未读为空；完成时若为空则补写。
    pub read_at: Option<DateTime<Utc>>,
    /// 完成时间；为空表示未完成。
    pub completed_at: Option<DateTime<Utc>>,
    /// 创建人用户 ID。
    pub created_by: Option<SnowflakeId>,
    /// 创建时间（UTC）。
    pub created_at: DateTime<Utc>,
}

/// 单次待办发送结果：解析后的收件人顺序与待办 ID 一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysTodoSendResult {
    /// 按解析顺序排列的收件人 ID。
    pub recipients: Vec<SnowflakeId>,
    /// 与收件人顺序一一对应的待办 ID。
    pub todo_ids: Vec<SnowflakeId>,
}

/// 单条待办完成结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysTodoCompleteResult {
    /// 待办 ID。
    pub id: SnowflakeId,
    /// 完成时间；重复完成返回原时间。
    pub completed_at: DateTime<Utc>,
    /// 已读时间；未读时随完成补写，已有已读时间则保留原值。
    pub read_at: DateTime<Utc>,
    /// 本次调用是否实际发生了未完成 → 已完成的状态变化。
    pub changed: bool,
}

/// 站内待办数据访问。
pub struct SysTodoRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysTodoRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 在同一事务内解析收件人、按收件人批量写入待办，并按需写发送审计。
    ///
    /// - 全员范围按当前工作区成员且账号启用快照，按用户 ID 升序排列；无启用用户时报错；
    /// - 指定用户逐个校验工作区归属与启用状态，任一不存在 / 非成员 / 已停用则整批失败；
    /// - 传入了审计元数据时，审计事件与待办记录在同一事务提交；
    /// - 任一校验或写入失败回滚事务，不留下部分记录或成功审计。
    pub async fn send(
        &self,
        sender_id: Option<SnowflakeId>,
        input: &SendMessageInput,
        audit: Option<&SendAuditMeta>,
    ) -> Result<SysTodoSendResult, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let recipients = resolve_recipients(&mut tx, workspace_id, &input.recipients).await?;
        let mut todo_ids = Vec::with_capacity(recipients.len());
        for recipient_id in &recipients {
            let id = self.inner.ids().next_id();
            sqlx::query(
                "INSERT INTO sys_todos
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
            todo_ids.push(id);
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
        Ok(SysTodoSendResult {
            recipients,
            todo_ids,
        })
    }

    /// 分页查询指定收件人的待办：按创建时间倒序、同时间按 ID 倒序。
    ///
    /// `completed` 为空时返回全部；`Some(false)` 仅未完成；`Some(true)` 仅已完成。
    pub async fn list_for_recipient(
        &self,
        recipient_id: SnowflakeId,
        completed: Option<bool>,
        page: PageParams,
    ) -> Result<(Vec<SysTodo>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysTodoRow>(
            "SELECT id, workspace_id, sender_id, recipient_id, title, content, level,
                    read_at, completed_at, created_by, created_at
             FROM sys_todos
             WHERE workspace_id = $1
               AND recipient_id = $2
               AND ($3::boolean IS NULL OR (completed_at IS NOT NULL) = $3::boolean)
             ORDER BY created_at DESC, id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(completed)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_todos
             WHERE workspace_id = $1
               AND recipient_id = $2
               AND ($3::boolean IS NULL OR (completed_at IS NOT NULL) = $3::boolean)",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(completed)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysTodo::from).collect(), total))
    }

    /// 查询指定收件人的未完成待办数量。
    pub async fn open_count_for_recipient(
        &self,
        recipient_id: SnowflakeId,
    ) -> Result<i64, StoreError> {
        let count = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_todos
             WHERE workspace_id = $1 AND recipient_id = $2 AND completed_at IS NULL",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(recipient_id.as_i64())
        .fetch_one(self.inner.pool())
        .await?;
        Ok(count)
    }

    /// 将指定收件人的单条待办标为已完成。
    ///
    /// - 未完成 → 已完成：写入完成时间，并在 `read_at` 为空时补写已读时间，返回 `changed = true`；
    /// - 已完成：幂等返回原完成时间与已读时间，`changed = false`；
    /// - 待办不存在、属于他人或不属于当前工作区：返回 `None`。
    pub async fn complete(
        &self,
        recipient_id: SnowflakeId,
        todo_id: SnowflakeId,
    ) -> Result<Option<SysTodoCompleteResult>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let updated = sqlx::query_as::<_, (i64, Option<DateTime<Utc>>, Option<DateTime<Utc>>)>(
            "UPDATE sys_todos
             SET completed_at = now(),
                 read_at = COALESCE(read_at, now())
             WHERE workspace_id = $1
               AND recipient_id = $2
               AND id = $3
               AND completed_at IS NULL
             RETURNING id, completed_at, read_at",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(todo_id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        if let Some((id, completed_at, read_at)) = updated {
            return Ok(Some(SysTodoCompleteResult {
                id: SnowflakeId::from(id),
                completed_at: completed_at.ok_or_else(|| {
                    StoreError::Conflict("todo completion timestamp was not persisted".to_owned())
                })?,
                read_at: read_at.ok_or_else(|| {
                    StoreError::Conflict("todo read timestamp was not persisted".to_owned())
                })?,
                changed: true,
            }));
        }
        let existing = sqlx::query_as::<_, (i64, Option<DateTime<Utc>>, Option<DateTime<Utc>>)>(
            "SELECT id, completed_at, read_at
             FROM sys_todos
             WHERE workspace_id = $1 AND recipient_id = $2 AND id = $3",
        )
        .bind(workspace_id)
        .bind(recipient_id.as_i64())
        .bind(todo_id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        let Some((id, completed_at, read_at)) = existing else {
            return Ok(None);
        };
        if completed_at.is_none() {
            return Err(StoreError::Conflict(
                "todo completion state changed concurrently".to_owned(),
            ));
        }
        let completed_at = completed_at.ok_or_else(|| {
            StoreError::Conflict("todo completion timestamp was not persisted".to_owned())
        })?;
        let read_at = read_at.ok_or_else(|| {
            StoreError::Conflict("todo read timestamp was not persisted".to_owned())
        })?;
        Ok(Some(SysTodoCompleteResult {
            id: SnowflakeId::from(id),
            completed_at,
            read_at,
            changed: false,
        }))
    }
}

/// `sys_todos` 行映射。
#[derive(sqlx::FromRow)]
struct SysTodoRow {
    id: i64,
    workspace_id: i64,
    sender_id: Option<i64>,
    recipient_id: i64,
    title: String,
    content: String,
    level: String,
    read_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
}

impl From<SysTodoRow> for SysTodo {
    fn from(row: SysTodoRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            sender_id: row.sender_id.map(SnowflakeId::from),
            recipient_id: SnowflakeId::from(row.recipient_id),
            title: row.title,
            content: row.content,
            level: row.level,
            read_at: row.read_at,
            completed_at: row.completed_at,
            created_by: row.created_by.map(SnowflakeId::from),
            created_at: row.created_at,
        }
    }
}
