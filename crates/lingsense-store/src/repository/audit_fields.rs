//! 域基础公共字段：创建部门、创建者、更新者与时间戳。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;

/// 数据权限与审计公共字段。
///
/// 仅当 domain 引用本结构时才在对应表中创建这些列；
/// 未引用的 domain 不建列，避免无意义的存储与写入成本。
#[derive(Debug, Clone)]
pub struct AuditFields {
    /// 创建部门；用于按部门区分数据权限。
    pub created_dept_id: Option<SnowflakeId>,
    /// 创建者用户 ID。
    pub created_by: Option<SnowflakeId>,
    /// 最近更新者用户 ID；从未更新时为空。
    pub updated_by: Option<SnowflakeId>,
    /// 创建时间（UTC）。
    pub created_at: DateTime<Utc>,
    /// 更新时间（UTC）。
    pub updated_at: DateTime<Utc>,
}
