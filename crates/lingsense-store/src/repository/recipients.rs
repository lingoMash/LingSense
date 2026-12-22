//! 统一发送的共享能力：收件人解析、启用成员选项与发送审计构造。
//!
//! 通知、消息与待办共用同一套收件人解析与审计口径，保证不同类别的发送行为一致。

use std::collections::{HashMap, HashSet};

use lingsense_core::id::SnowflakeId;
use lingsense_core::message::{MessageRecipients, SendKind};
use serde_json::json;

use super::{SysAuditEntry, insert_audit};
use crate::error::StoreError;

/// 工作区启用成员的精简选项，供发送页选择收件人。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysRecipientOption {
    /// 用户 ID。
    pub id: SnowflakeId,
    /// 登录用户名。
    pub username: String,
    /// 昵称。
    pub nickname: String,
}

/// 统一发送审计元数据：由接口层从认证主体与已校验入参构造，不包含正文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendAuditMeta {
    /// 操作者稳定标识（如 `user:<id>`）。
    pub actor: String,
    /// 操作者用户 ID。
    pub actor_id: Option<SnowflakeId>,
    /// 操作者所属部门。
    pub actor_dept_id: Option<SnowflakeId>,
    /// 消息类别。
    pub kind: SendKind,
    /// 去除首尾空白后的标题。
    pub title: String,
}

/// 构造统一发送成功的审计事件。
///
/// 明细包含类别、目标范围（全员或指定人数）、实际投递人数、标题与结果，不含正文全文。
pub(crate) fn build_send_audit_entry(
    meta: &SendAuditMeta,
    requested: &MessageRecipients,
    recipient_count: usize,
) -> SysAuditEntry {
    let (scope, target_count) = match requested {
        MessageRecipients::All => ("all", None),
        MessageRecipients::Users(ids) => {
            // 指定用户按去重后的目标人数记录，避免重复 ID 放大审计口径。
            let unique: HashSet<SnowflakeId> = ids.iter().copied().collect();
            ("users", Some(unique.len()))
        }
    };
    let mut detail = json!({
        "kind": meta.kind.as_str(),
        "scope": scope,
        "recipientCount": recipient_count,
        "title": meta.title,
        "result": "success",
    });
    if let Some(count) = target_count {
        detail["targetCount"] = json!(count);
    }
    SysAuditEntry::new(meta.actor.clone(), "system.message.send")
        .with_actor_context(meta.actor_id, meta.actor_dept_id)
        .target(format!("{}:{}", meta.kind.as_str(), meta.title))
        .detail(detail)
}

/// 在发送事务内写入一条发送成功审计事件。
pub(crate) async fn insert_send_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    audit_id: SnowflakeId,
    meta: &SendAuditMeta,
    requested: &MessageRecipients,
    recipient_count: usize,
) -> Result<(), StoreError> {
    let entry = build_send_audit_entry(meta, requested, recipient_count);
    insert_audit(tx, workspace_id, audit_id, &entry).await
}

/// 在同一事务内解析收件人范围。
pub(crate) async fn resolve_recipients(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    recipients: &MessageRecipients,
) -> Result<Vec<SnowflakeId>, StoreError> {
    match recipients {
        MessageRecipients::All => resolve_all_recipients(tx, workspace_id).await,
        MessageRecipients::Users(ids) => resolve_user_recipients(tx, workspace_id, ids).await,
    }
}

/// 全体启用成员快照：工作区成员且账号启用，按用户 ID 升序。
async fn resolve_all_recipients(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
) -> Result<Vec<SnowflakeId>, StoreError> {
    let rows = sqlx::query_scalar::<_, i64>(
        "SELECT user_account.id
         FROM sys_memberships AS membership
         JOIN sys_users AS user_account ON user_account.id = membership.user_id
         WHERE membership.workspace_id = $1
           AND user_account.status = 'active'
         ORDER BY user_account.id ASC",
    )
    .bind(workspace_id.as_i64())
    .fetch_all(&mut **tx)
    .await?;
    if rows.is_empty() {
        return Err(StoreError::Invalid(
            "workspace has no active recipients".to_owned(),
        ));
    }
    Ok(rows.into_iter().map(SnowflakeId::from).collect())
}

/// 指定用户校验：去重保留首次顺序，逐个要求存在、属于当前工作区且处于启用状态。
async fn resolve_user_recipients(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: SnowflakeId,
    requested: &[SnowflakeId],
) -> Result<Vec<SnowflakeId>, StoreError> {
    if requested.is_empty() {
        return Err(StoreError::Invalid(
            "recipients must contain at least one user id".to_owned(),
        ));
    }
    let mut seen = HashSet::with_capacity(requested.len());
    let mut ordered = Vec::with_capacity(requested.len());
    for id in requested {
        if seen.insert(*id) {
            ordered.push(*id);
        }
    }
    let raw_ids: Vec<i64> = ordered.iter().map(|id| id.as_i64()).collect();
    let rows = sqlx::query_as::<_, (i64, String, bool)>(
        "SELECT user_account.id,
                user_account.status,
                (membership.user_id IS NOT NULL) AS is_member
         FROM sys_users AS user_account
         LEFT JOIN sys_memberships AS membership
           ON membership.user_id = user_account.id AND membership.workspace_id = $1
         WHERE user_account.id = ANY($2)",
    )
    .bind(workspace_id.as_i64())
    .bind(&raw_ids)
    .fetch_all(&mut **tx)
    .await?;
    let mut accounts: HashMap<i64, (String, bool)> = HashMap::with_capacity(rows.len());
    for (id, status, is_member) in rows {
        accounts.insert(id, (status, is_member));
    }
    let mut recipients = Vec::with_capacity(ordered.len());
    for id in ordered {
        let Some((status, is_member)) = accounts.get(&id.as_i64()) else {
            return Err(StoreError::Invalid(format!(
                "recipient {id} does not exist"
            )));
        };
        if !*is_member {
            return Err(StoreError::Invalid(format!(
                "recipient {id} is not a member of this workspace"
            )));
        }
        if status != "active" {
            return Err(StoreError::Invalid(format!("recipient {id} is disabled")));
        }
        recipients.push(id);
    }
    Ok(recipients)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(kind: SendKind) -> SendAuditMeta {
        SendAuditMeta {
            actor: "user:42".to_owned(),
            actor_id: Some(SnowflakeId::from(42)),
            actor_dept_id: Some(SnowflakeId::from(7)),
            kind,
            title: "发送标题".to_owned(),
        }
    }

    #[test]
    fn builds_all_scope_audit_detail_without_content() {
        let entry =
            build_send_audit_entry(&meta(SendKind::Notification), &MessageRecipients::All, 5);
        assert_eq!(entry.actor, "user:42");
        assert_eq!(entry.actor_id, Some(SnowflakeId::from(42)));
        assert_eq!(entry.actor_dept_id, Some(SnowflakeId::from(7)));
        assert_eq!(entry.action, "system.message.send");
        assert_eq!(entry.target.as_deref(), Some("notification:发送标题"));
        assert_eq!(
            entry.detail,
            json!({
                "kind": "notification",
                "scope": "all",
                "recipientCount": 5,
                "title": "发送标题",
                "result": "success"
            })
        );
        assert!(
            entry.detail.get("content").is_none(),
            "审计明细不得包含正文"
        );
    }

    #[test]
    fn builds_users_scope_audit_detail_with_target_count() {
        let ids = vec![
            SnowflakeId::from(10),
            SnowflakeId::from(20),
            SnowflakeId::from(30),
        ];
        let entry =
            build_send_audit_entry(&meta(SendKind::Message), &MessageRecipients::Users(ids), 3);
        assert_eq!(entry.target.as_deref(), Some("message:发送标题"));
        assert_eq!(
            entry.detail,
            json!({
                "kind": "message",
                "scope": "users",
                "targetCount": 3,
                "recipientCount": 3,
                "title": "发送标题",
                "result": "success"
            })
        );
    }
}
