//! 模型用量写入；日预算与报表的聚合源。

use lingsense_core::id::SnowflakeId;

use super::Repository;
use crate::db::Database;
use crate::error::StoreError;
use crate::scope::WorkspaceScope;

/// 一条待写入的模型用量，写入 `sys_usage_records`。
#[derive(Debug, Clone)]
pub struct SysUsageRecordInput {
    /// 所属 run；直调或 spike 通道为空。
    pub run_id: Option<SnowflakeId>,
    /// 触发调用的用户；系统任务为空。
    pub actor_id: Option<SnowflakeId>,
    /// 模型标识。
    pub model: String,
    /// 输入 Token 数。
    pub input_tokens: u64,
    /// 输出 Token 数。
    pub output_tokens: u64,
    /// 供应商未回传用量时为 `true`。
    pub estimated: bool,
    /// 业务编码（统一模型调用 API）；其他调用通道为空。
    pub biz_code: Option<String>,
}

/// 用量台账写入；workspace_id 只取自范围条件。
pub struct SysUsageRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysUsageRepository<'a> {
    /// 由数据访问层入口与范围条件构造。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 追加一条用量记录，返回记录 ID。
    pub async fn record(&self, input: SysUsageRecordInput) -> Result<SnowflakeId, StoreError> {
        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_usage_records
                 (id, workspace_id, run_id, actor_id, model, input_tokens, output_tokens,
                  estimated, biz_code)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(id.as_i64())
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(input.run_id.map(SnowflakeId::as_i64))
        .bind(input.actor_id.map(SnowflakeId::as_i64))
        .bind(&input.model)
        .bind(token_count(input.input_tokens))
        .bind(token_count(input.output_tokens))
        .bind(input.estimated)
        .bind(input.biz_code.as_deref())
        .execute(self.inner.pool())
        .await?;
        Ok(id)
    }
}

/// Token 数写入 BIGINT；超出 i64 上限时饱和，避免计数器溢出回绕。
fn token_count(tokens: u64) -> i64 {
    i64::try_from(tokens).unwrap_or(i64::MAX)
}
