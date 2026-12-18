//! 脚本调用上下文：调用者身份与不可变数据范围。
//!
//! 由入口层从认证主体构造，随一次脚本调用下传；脚本只能读取，不能修改。

use serde::{Deserialize, Serialize};

use crate::id::SnowflakeId;

/// 脚本调用者的行级数据范围；多角色合并结果，一次调用内只生成一次。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDataScope {
    /// 是否不受部门限制（超级管理员或任一角色为「全部数据」）。
    pub all: bool,
    /// 可见部门 ID 集合。
    #[serde(default)]
    pub dept_ids: Vec<SnowflakeId>,
    /// 仅本人范围。
    #[serde(default)]
    pub self_id: Option<SnowflakeId>,
}

impl ScriptDataScope {
    /// 由可见性字段构造数据范围。
    pub fn new(all: bool, dept_ids: Vec<SnowflakeId>, self_id: Option<SnowflakeId>) -> Self {
        Self {
            all,
            dept_ids,
            self_id,
        }
    }
}

/// 一次脚本调用的调用者上下文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCaller {
    /// 调用者用户 ID；API Key 归属到所有者，系统任务为空。
    #[serde(default)]
    pub user_id: Option<SnowflakeId>,
    /// 调用者所属部门。
    #[serde(default)]
    pub dept_id: Option<SnowflakeId>,
    /// 调用者数据范围。
    pub data_scope: ScriptDataScope,
    /// 调用者权限码快照（菜单/按钮码与工具码的并集）；`*` 表示全部权限。
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl ScriptCaller {
    /// 是否拥有指定权限码；持有通配符 `*` 时恒为真。
    pub fn has_permission(&self, code: &str) -> bool {
        self.permissions
            .iter()
            .any(|permission| permission == "*" || permission == code)
    }
}
