//! 数据权限：统一的数据可见性范围与 SQL 条件自动拼装。
//!
//! 认证层按调用者全部启用角色合并生成 [`DataScope`]，随请求以不可变引用下传；
//! 需要行级裁剪的查询实现 [`DataScopeTarget`] 声明部门列与人员列，再由
//! [`DataScope::predicate`] 生成参数化条件。查询方法只需把条件片段追加到 SQL，
//! 并通过 [`BindDataScope`] 绑定参数，不再各自手写范围逻辑。
//!
//! 该机制等价于 RuoYi 的 `@DataScope` 拦截器：范围条件由唯一入口生成，
//! 是否裁剪由具体查询函数是否声明 `DataScopeTarget` 决定。

use lingsense_core::id::SnowflakeId;
use sqlx::Postgres;
use sqlx::postgres::PgArguments;
use sqlx::query::{QueryAs, QueryScalar};

/// 数据可见性范围；与角色可见性（谁能看到角色）无关。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataScope {
    /// 是否不受部门限制（超级管理员或任一角色为「全部数据」）。
    pub all: bool,
    /// 可见部门 ID 集合。
    pub dept_ids: Vec<SnowflakeId>,
    /// 仅本人范围。
    pub self_id: Option<SnowflakeId>,
}

impl DataScope {
    /// 构造数据范围。
    pub fn new(all: bool, dept_ids: Vec<SnowflakeId>, self_id: Option<SnowflakeId>) -> Self {
        Self {
            all,
            dept_ids,
            self_id,
        }
    }

    /// 不受限制的数据范围。
    pub fn unrestricted() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    /// 生成参数化条件片段，参数序号从 `start` 开始。
    ///
    /// 固定占用三个参数：`$start` 全量标记、`$start + 1` 部门数组、`$start + 2` 本人 ID。
    /// 返回片段以 ` AND (...)` 开头，调用方需保证后续参数从 `start + 3` 开始编号。
    pub fn predicate<T: DataScopeTarget>(&self, start: usize) -> ScopePredicate {
        let dept_param = start + 1;
        let owner_param = start + 2;
        let bypass = T::BYPASS_CLAUSE
            .map(|clause| format!("{clause} OR "))
            .unwrap_or_default();
        ScopePredicate {
            clause: format!(
                " AND ({bypass}${start}::boolean OR {dept} = ANY(${dept_param}::bigint[]) OR {owner} = ${owner_param}::bigint)",
                dept = T::DEPT_COLUMN,
                owner = T::OWNER_COLUMN,
            ),
            all: self.all,
            dept_ids: self.dept_ids.iter().map(|id| id.as_i64()).collect(),
            self_id: self.self_id.map(|id| id.as_i64()),
        }
    }
}

/// 数据范围查询标识：声明某个查询按哪些列裁剪。
///
/// 实现该 trait 的标记类型即“函数标识”，等价于 RuoYi 注解上的部门别名与用户别名。
pub trait DataScopeTarget {
    /// 部门归属列，如 `u.dept_id`。
    const DEPT_COLUMN: &'static str;
    /// 人员归属列，如 `u.id` 或 `f.created_by`。
    const OWNER_COLUMN: &'static str;
    /// 命中该条件时跳过数据范围收窄，用于系统内置等全局数据。
    const BYPASS_CLAUSE: Option<&'static str> = None;
}

/// 自动拼装的数据范围条件与绑定值。
#[derive(Debug, Clone)]
pub struct ScopePredicate {
    clause: String,
    all: bool,
    dept_ids: Vec<i64>,
    self_id: Option<i64>,
}

impl ScopePredicate {
    /// 返回以 ` AND (` 开头的 SQL 片段，参数序号已在生成时确定。
    pub fn clause(&self) -> &str {
        &self.clause
    }
}

/// 把数据范围绑定值按占位符顺序写入查询。
pub trait BindDataScope<'q>: Sized {
    /// 依次绑定全量标记、部门数组与本人 ID。
    fn bind_data_scope(self, scope: &'q ScopePredicate) -> Self;
}

impl<'q, O> BindDataScope<'q> for QueryAs<'q, Postgres, O, PgArguments> {
    fn bind_data_scope(self, scope: &'q ScopePredicate) -> Self {
        self.bind(scope.all)
            .bind(&scope.dept_ids)
            .bind(scope.self_id)
    }
}

impl<'q, O> BindDataScope<'q> for QueryScalar<'q, Postgres, O, PgArguments> {
    fn bind_data_scope(self, scope: &'q ScopePredicate) -> Self {
        self.bind(scope.all)
            .bind(&scope.dept_ids)
            .bind(scope.self_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{DataScope, DataScopeTarget};
    use lingsense_core::id::SnowflakeId;

    struct UserScope;

    impl DataScopeTarget for UserScope {
        const DEPT_COLUMN: &'static str = "u.dept_id";
        const OWNER_COLUMN: &'static str = "u.id";
    }

    struct SystemRoleScope;

    impl DataScopeTarget for SystemRoleScope {
        const DEPT_COLUMN: &'static str = "role.created_dept_id";
        const OWNER_COLUMN: &'static str = "role.created_by";
        const BYPASS_CLAUSE: Option<&'static str> = Some("role.is_system");
    }

    #[test]
    fn predicate_uses_continuous_placeholders() {
        let scope = DataScope::new(
            false,
            vec![SnowflakeId::from_raw(1), SnowflakeId::from_raw(2)],
            Some(SnowflakeId::from_raw(3)),
        );
        let predicate = scope.predicate::<UserScope>(5);
        assert_eq!(
            predicate.clause(),
            " AND ($5::boolean OR u.dept_id = ANY($6::bigint[]) OR u.id = $7::bigint)"
        );
    }

    #[test]
    fn unrestricted_scope_short_circuits() {
        let predicate = DataScope::unrestricted().predicate::<UserScope>(3);
        assert!(predicate.clause().contains("$3::boolean"));
        assert!(predicate.clause().contains("u.dept_id = ANY($4::bigint[])"));
    }

    #[test]
    fn bypass_clause_keeps_system_rows_visible() {
        let predicate = DataScope::new(false, Vec::new(), None).predicate::<SystemRoleScope>(4);
        assert_eq!(
            predicate.clause(),
            " AND (role.is_system OR $4::boolean OR role.created_dept_id = ANY($5::bigint[]) OR role.created_by = $6::bigint)"
        );
    }
}
