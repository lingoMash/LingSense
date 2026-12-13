//! 工作区数据范围：所有 workspace 级查询的唯一入口条件。

use lingsense_core::id::SnowflakeId;

/// 默认工作区 ID：纪元时间 + 节点 1023 + 序列 1，与首个迁移的种子数据一致。
pub const DEFAULT_WORKSPACE_ID: SnowflakeId = SnowflakeId::from_raw(4_190_209);

/// 工作区范围条件：由唯一生成器产出后以不可变引用逐层下传。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceScope {
    workspace_id: SnowflakeId,
}

impl WorkspaceScope {
    /// 按已认证上下文的工作区构造；S12 接入 JWT 后从 claims 注入。
    pub fn new(workspace_id: SnowflakeId) -> Self {
        Self { workspace_id }
    }

    /// 启动与运维任务使用的默认工作区范围，对应迁移种子。
    pub fn bootstrap() -> Self {
        Self::new(DEFAULT_WORKSPACE_ID)
    }

    /// 范围条件对应的 workspace_id，只应流入 Repository 的查询条件。
    pub fn workspace_id(&self) -> SnowflakeId {
        self.workspace_id
    }
}

#[cfg(test)]
mod tests {
    use lingsense_core::id::IdGenerator;

    use super::*;

    #[test]
    fn bootstrap_points_at_seeded_default_workspace() {
        assert_eq!(
            WorkspaceScope::bootstrap().workspace_id().as_i64(),
            4_190_209
        );
        assert_eq!(
            WorkspaceScope::bootstrap().workspace_id(),
            DEFAULT_WORKSPACE_ID
        );
    }

    #[test]
    fn scope_keeps_given_workspace() {
        let id = IdGenerator::new(0).expect("valid node id").next_id();
        assert_eq!(WorkspaceScope::new(id).workspace_id(), id);
    }
}
