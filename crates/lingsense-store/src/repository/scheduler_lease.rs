//! 调度器租约：部署全局单行的条件写选主。
//!
//! 租约只用于降载（仅 leader 扫描、派发与回收）和 `scheduler_leader` 观测；
//! 触发与运行的唯一性由任务行锁和台账唯一约束保证，不依赖本表。

use chrono::{DateTime, Utc};

use crate::db::Database;
use crate::error::StoreError;

/// 调度器租约数据访问。
pub struct SysSchedulerLeaseRepository<'a> {
    database: &'a Database,
}

impl<'a> SysSchedulerLeaseRepository<'a> {
    /// 构造仓库；租约表为部署全局单行，不接收工作区范围。
    pub fn new(database: &'a Database) -> Self {
        Self { database }
    }

    /// 尝试获取或续租；返回 `true` 表示租约当前由 `holder_id` 持有。
    ///
    /// 同一持有者未过期时续期并保留原 `acquired_at`；其他持有者仅在租约到期后接管。
    pub async fn try_acquire_or_renew(
        &self,
        name: &str,
        holder_id: &str,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let row: Option<(String,)> = sqlx::query_as(
            "INSERT INTO sys_scheduler_leases (name, holder_id, acquired_at, renewed_at, expires_at)
             VALUES ($1, $2, $3, $3, $4)
             ON CONFLICT (name) DO UPDATE
             SET holder_id = EXCLUDED.holder_id,
                 acquired_at = CASE
                     WHEN sys_scheduler_leases.holder_id = EXCLUDED.holder_id
                      AND sys_scheduler_leases.expires_at > EXCLUDED.renewed_at
                     THEN sys_scheduler_leases.acquired_at
                     ELSE EXCLUDED.acquired_at
                 END,
                 renewed_at = EXCLUDED.renewed_at,
                 expires_at = EXCLUDED.expires_at
             WHERE sys_scheduler_leases.holder_id = EXCLUDED.holder_id
                OR sys_scheduler_leases.expires_at <= EXCLUDED.renewed_at
             RETURNING holder_id",
        )
        .bind(name)
        .bind(holder_id)
        .bind(now)
        .bind(expires_at)
        .fetch_optional(self.database.pool())
        .await?;
        Ok(row.is_some_and(|(holder,)| holder == holder_id))
    }
}
