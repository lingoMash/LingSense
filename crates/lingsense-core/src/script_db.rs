//! 脚本数据库能力契约：装载期脚本 SQL 执行与运行期 `db` Host API。
//!
//! 接口刻意保持同步：Rhai 的 Host API 与脚本装载体都在阻塞线程中执行，异步存储实现
//! 负责在自身边界内完成桥接。

use serde::Deserialize;
use serde_json::Value;

use crate::script_context::ScriptDataScope;

/// 脚本数据库访问错误；只包含可对外展示的简短说明。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ScriptDbError {
    /// 失败原因。
    pub message: String,
}

impl ScriptDbError {
    /// 以说明文本创建错误。
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// 一次装载中单个脚本的 SQL 批次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSqlBatch {
    /// 脚本 ID。
    pub script_id: String,
    /// 脚本 SQL 原文。
    pub sql: String,
}

/// 脚本行级数据范围查询目标：声明基础查询中用于裁剪结果的列名。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptScopeTarget {
    /// 部门归属列，如 `created_dept_id`；可带查询中的表别名，如 `a.created_dept_id`。
    pub dept: String,
    /// 人员归属列，如 `created_by`；可带查询中的表别名，如 `a.created_by`。
    pub owner: String,
}

/// 脚本数据库端口；实现必须允许在脚本装载与 Rhai 阻塞执行线程中调用。
pub trait ScriptDb: Send + Sync {
    /// 在单个事务内按顺序执行本次装载的全部脚本 SQL；任一失败整体回滚。
    fn apply_scripts(&self, batches: &[ScriptSqlBatch]) -> Result<(), ScriptDbError>;

    /// 执行查询并返回行对象数组。
    fn query(&self, sql: &str, params: &[Value]) -> Result<Value, ScriptDbError>;

    /// 在行级数据范围约束下执行查询并返回行对象数组。
    ///
    /// `sql` 必须已包含可追加 `AND (...)` 的 `WHERE` 条件；实现负责按 `target` 追加
    /// 范围条件，并在脚本参数之后绑定 `scope` 的全量标记、部门数组与本人 ID。
    fn query_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<Value, ScriptDbError>;

    /// 在行级数据范围约束下执行写入语句并返回受影响行数。
    ///
    /// `sql` 必须已包含可追加 `AND (...)` 的 `WHERE` 条件（UPDATE / DELETE）；
    /// 实现负责按 `target` 追加范围条件，并在脚本参数之后绑定 `scope` 的全量标记、
    /// 部门数组与本人 ID。
    fn exec_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<u64, ScriptDbError>;

    /// 执行写入或 DDL 语句并返回受影响行数。
    fn exec(&self, sql: &str, params: &[Value]) -> Result<u64, ScriptDbError>;
}
