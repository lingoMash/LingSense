//! 知识库读取与管理权限判定：以知识库归属部门为锚点的纯函数。
//!
//! 操作者部门祖先链在请求入口一次性读取后以不可变 [`KnowledgeActor`] 下传，
//! 判定逻辑不触碰数据库，便于表驱动测试。

use lingsense_core::id::SnowflakeId;
use lingsense_store::{
    Database, KNOWLEDGE_SCOPE_ALL, KNOWLEDGE_SCOPE_DEPT, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN, KbBase,
    StoreError, SysDepartmentRepository, WorkspaceScope,
};

use crate::error::KnowledgeError;

/// 越权管理的原因码（写入 `details.reason`）。
pub const FORBIDDEN_REASON_OWNER_DEPT: &str = "knowledge_owner_dept_exceeds_actor";

/// 知识库操作者上下文：超管 / 全量数据范围标记、所属部门祖先链与下级部门集合。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnowledgeActor {
    /// 是否超级管理员（可读全部、可管全部、可指定任意归属部门）。
    pub is_super_admin: bool,
    /// 读取是否不受部门限制（超管或任一角色数据范围为「全部」）。
    pub read_all: bool,
    /// 所属部门；无部门为空。
    pub dept_id: Option<SnowflakeId>,
    /// 读取判定用部门链：祖先部门（不含自身）加自身；无部门时为空。
    pub dept_chain: Vec<SnowflakeId>,
    /// 管理判定用部门集合：所属部门及其所有下级部门（含自身）；无部门时为空。
    pub managed_dept_ids: Vec<SnowflakeId>,
}

impl KnowledgeActor {
    /// 由认证快照、部门祖先链与下级部门集合构造。
    ///
    /// `dept_ancestors` 为祖先部门 ID（不含自身），`dept_descendants` 为所有下级部门 ID
    /// （不含自身）；无部门时两者均应为空。
    pub fn from_parts(
        is_super_admin: bool,
        visibility_all: bool,
        dept_id: Option<SnowflakeId>,
        dept_ancestors: &[SnowflakeId],
        dept_descendants: &[SnowflakeId],
    ) -> Self {
        let mut dept_chain = dept_ancestors.to_vec();
        let mut managed_dept_ids = dept_descendants.to_vec();
        if let Some(dept) = dept_id {
            if !dept_chain.contains(&dept) {
                dept_chain.push(dept);
            }
            if !managed_dept_ids.contains(&dept) {
                managed_dept_ids.push(dept);
            }
        }
        Self {
            is_super_admin,
            read_all: is_super_admin || visibility_all,
            dept_id,
            dept_chain,
            managed_dept_ids,
        }
    }

    /// 是否可读指定知识库。
    pub fn can_read(&self, base: &KbBase) -> bool {
        if self.read_all {
            return true;
        }
        match base.read_scope.as_str() {
            KNOWLEDGE_SCOPE_ALL => true,
            // 本部门：仅归属部门本身，不含下级部门。
            KNOWLEDGE_SCOPE_DEPT => self.dept_id == Some(base.owner_dept_id),
            // 部门及以下：查看者所属部门在归属部门子树内（归属部门出现在查看者部门链中）。
            KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN => self.dept_chain.contains(&base.owner_dept_id),
            _ => false,
        }
    }

    /// 是否可管理指定知识库：超管，或归属部门在操作者本部门及以下（子树内）。
    pub fn can_manage(&self, base: &KbBase) -> bool {
        self.is_super_admin || self.managed_dept_ids.contains(&base.owner_dept_id)
    }

    /// 是否可把知识库归属部门设为指定部门：超管，或目标部门在操作者本部门及以下（子树内）。
    pub fn can_assign_owner_dept(&self, dept_id: SnowflakeId) -> bool {
        self.is_super_admin || self.managed_dept_ids.contains(&dept_id)
    }

    /// 校验可读：不可见统一按不存在处理。
    pub fn ensure_can_read(&self, base: &KbBase) -> Result<(), KnowledgeError> {
        if self.can_read(base) {
            Ok(())
        } else {
            Err(KnowledgeError::NotFound(
                "knowledge base not found".to_owned(),
            ))
        }
    }

    /// 校验可管理：不可读按不存在处理；可读但越权返回禁止。
    pub fn ensure_can_manage(&self, base: &KbBase) -> Result<(), KnowledgeError> {
        if !self.can_read(base) {
            return Err(KnowledgeError::NotFound(
                "knowledge base not found".to_owned(),
            ));
        }
        if self.can_manage(base) {
            Ok(())
        } else {
            Err(KnowledgeError::Forbidden(
                FORBIDDEN_REASON_OWNER_DEPT.to_owned(),
            ))
        }
    }
}

/// 解析逗号分隔的 ID 路径（部门祖先列）。
pub fn parse_id_path(value: &str) -> Vec<SnowflakeId> {
    value
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .map(SnowflakeId::from)
        .collect()
}

/// 读取操作者所属部门并构造 [`KnowledgeActor`]；无部门或部门已不存在时两个集合均为空。
pub async fn load_actor(
    database: &Database,
    scope: &WorkspaceScope,
    is_super_admin: bool,
    visibility_all: bool,
    dept_id: Option<SnowflakeId>,
) -> Result<KnowledgeActor, StoreError> {
    let mut ancestors = Vec::new();
    let mut descendants = Vec::new();
    if let Some(dept_id) = dept_id {
        let departments = SysDepartmentRepository::new(database, scope)
            .list_all()
            .await?;
        for department in &departments {
            let department_ancestors = parse_id_path(&department.ancestors);
            if department.id == dept_id {
                ancestors = department_ancestors.clone();
            }
            if department.id == dept_id || department_ancestors.contains(&dept_id) {
                descendants.push(department.id);
            }
        }
    }
    Ok(KnowledgeActor::from_parts(
        is_super_admin,
        visibility_all,
        dept_id,
        &ancestors,
        &descendants,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lingsense_store::KbBase;

    fn id(value: i64) -> SnowflakeId {
        SnowflakeId::from(value)
    }

    fn base(owner: i64, scope: &str) -> KbBase {
        KbBase {
            id: id(1),
            workspace_id: id(10),
            name: "kb".to_owned(),
            description: String::new(),
            owner_dept_id: id(owner),
            owner_dept_name: None,
            read_scope: scope.to_owned(),
            object_prefix: "knowledge/10/kb/".to_owned(),
            category_count: 0,
            document_count: 0,
            version: 1,
            created_dept_id: None,
            created_by: None,
            updated_by: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn read_scope_all_is_visible_to_everyone_without_dept() {
        let actor = KnowledgeActor::from_parts(false, false, None, &[], &[]);
        assert!(actor.can_read(&base(100, KNOWLEDGE_SCOPE_ALL)));
        assert!(!actor.can_read(&base(100, KNOWLEDGE_SCOPE_DEPT)));
        assert!(!actor.can_read(&base(100, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
    }

    #[test]
    fn dept_scope_only_matches_exact_department() {
        // 部门树：根 1 -> 二级 2 -> 三级 3
        let child_actor =
            KnowledgeActor::from_parts(false, false, Some(id(3)), &[id(1), id(2)], &[]);
        assert!(!child_actor.can_read(&base(2, KNOWLEDGE_SCOPE_DEPT)));
        assert!(child_actor.can_read(&base(3, KNOWLEDGE_SCOPE_DEPT)));
        assert!(child_actor.can_read(&base(1, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
        assert!(child_actor.can_read(&base(2, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
        assert!(child_actor.can_read(&base(3, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
        let root_actor =
            KnowledgeActor::from_parts(false, false, Some(id(1)), &[], &[id(2), id(3)]);
        assert!(!root_actor.can_read(&base(2, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
    }

    #[test]
    fn super_admin_and_full_visibility_bypass_department_scope() {
        let super_admin = KnowledgeActor::from_parts(true, false, None, &[], &[]);
        assert!(super_admin.can_read(&base(999, KNOWLEDGE_SCOPE_DEPT)));
        let full_visibility = KnowledgeActor::from_parts(false, true, Some(id(5)), &[], &[]);
        assert!(full_visibility.can_read(&base(999, KNOWLEDGE_SCOPE_DEPT)));
        assert!(full_visibility.can_read(&base(999, KNOWLEDGE_SCOPE_DEPT_AND_CHILDREN)));
    }

    #[test]
    fn manage_requires_owner_department_within_actor_subtree() {
        // 操作者在二级部门 2（祖先 1，下级 3）：可管 2、3；不可管上级 1 或其他部门 4。
        let actor = KnowledgeActor::from_parts(false, true, Some(id(2)), &[id(1)], &[id(3)]);
        assert!(actor.can_manage(&base(2, KNOWLEDGE_SCOPE_ALL)));
        assert!(actor.can_manage(&base(3, KNOWLEDGE_SCOPE_ALL)));
        assert!(!actor.can_manage(&base(1, KNOWLEDGE_SCOPE_ALL)));
        assert!(!actor.can_manage(&base(4, KNOWLEDGE_SCOPE_ALL)));
        let super_admin = KnowledgeActor::from_parts(true, false, None, &[], &[]);
        assert!(super_admin.can_manage(&base(4, KNOWLEDGE_SCOPE_DEPT)));
        // 可读但不可管 → 403；不可读 → 404。
        assert!(matches!(
            actor.ensure_can_manage(&base(4, KNOWLEDGE_SCOPE_ALL)),
            Err(KnowledgeError::Forbidden(reason)) if reason == FORBIDDEN_REASON_OWNER_DEPT
        ));
        let dept_only = KnowledgeActor::from_parts(false, false, Some(id(2)), &[id(1)], &[id(3)]);
        assert!(matches!(
            dept_only.ensure_can_manage(&base(4, KNOWLEDGE_SCOPE_DEPT)),
            Err(KnowledgeError::NotFound(_))
        ));
    }

    #[test]
    fn owner_dept_assignment_is_limited_to_actor_subtree() {
        let actor = KnowledgeActor::from_parts(false, false, Some(id(2)), &[id(1)], &[id(3)]);
        assert!(actor.can_assign_owner_dept(id(2)));
        assert!(actor.can_assign_owner_dept(id(3)));
        assert!(!actor.can_assign_owner_dept(id(1)));
        assert!(!actor.can_assign_owner_dept(id(4)));
        let super_admin = KnowledgeActor::from_parts(true, false, None, &[], &[]);
        assert!(super_admin.can_assign_owner_dept(id(4)));
    }

    #[test]
    fn parses_comma_separated_ancestor_path() {
        assert_eq!(parse_id_path("1,2,3"), vec![id(1), id(2), id(3)]);
        assert_eq!(parse_id_path(""), Vec::<SnowflakeId>::new());
        assert_eq!(parse_id_path("x, 7 ,y"), vec![id(7)]);
    }
}
