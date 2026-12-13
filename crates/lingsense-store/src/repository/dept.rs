//! 部门树：CRUD、类型字典校验、子树范围与删除保护。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 部门实体，对应 `sys_departments`。
#[derive(Debug, Clone)]
pub struct SysDepartment {
    /// 部门 ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 上级部门。
    pub parent_id: Option<SnowflakeId>,
    /// 祖先 ID 路径，逗号分隔。
    pub ancestors: String,
    /// 部门类型字典值。
    pub dept_type: String,
    /// 中文名。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 状态：active / disabled。
    pub status: String,
    /// 系统内置部门。
    pub is_system: bool,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 部门创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysDepartmentInput {
    /// 上级部门；`None` 表示根节点。
    pub parent_id: Option<SnowflakeId>,
    /// 部门类型字典值。
    pub dept_type: String,
    /// 中文名。
    pub name: String,
    /// 英文名。
    pub name_en: Option<String>,
    /// 排序值。
    pub sort: i32,
    /// 状态。
    pub status: String,
}

/// 部门数据访问。
pub struct SysDepartmentRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysDepartmentRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 读取当前工作区全部部门，按排序值升序。
    pub async fn list_all(&self) -> Result<Vec<SysDepartment>, StoreError> {
        let rows = sqlx::query_as::<_, SysDepartmentRow>(
            "SELECT id, workspace_id, parent_id, ancestors, dept_type, name, name_en,
                    sort, status, is_system, version, created_at, updated_at
             FROM sys_departments
             WHERE workspace_id = $1
             ORDER BY sort, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysDepartment::from).collect())
    }

    /// 按 ID 读取部门。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysDepartment>, StoreError> {
        let row = sqlx::query_as::<_, SysDepartmentRow>(
            "SELECT id, workspace_id, parent_id, ancestors, dept_type, name, name_en,
                    sort, status, is_system, version, created_at, updated_at
             FROM sys_departments
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysDepartment::from))
    }

    /// 新建部门，并在同一事务内写审计。
    pub async fn create(
        &self,
        input: SysDepartmentInput,
        audit: &SysAuditEntry,
    ) -> Result<SysDepartment, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        self.ensure_type(&mut tx, &input.dept_type).await?;

        let ancestors = match input.parent_id {
            Some(parent_id) => {
                let parent = sqlx::query_as::<_, (i64, String)>(
                    "SELECT id, ancestors FROM sys_departments
                     WHERE workspace_id = $1 AND id = $2",
                )
                .bind(workspace_id.as_i64())
                .bind(parent_id.as_i64())
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| StoreError::Invalid("parent department not found".to_owned()))?;
                if parent.1.is_empty() {
                    parent_id.to_string()
                } else {
                    format!("{},{}", parent.1, parent.0)
                }
            }
            None => String::new(),
        };

        let id = self.inner.ids().next_id();
        sqlx::query(
            "INSERT INTO sys_departments
                 (id, workspace_id, parent_id, ancestors, dept_type, name, name_en,
                  sort, status, is_system, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, false, 1)",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&ancestors)
        .bind(&input.dept_type)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.sort)
        .bind(&input.status)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;

        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;

        Ok(SysDepartment {
            id,
            workspace_id,
            parent_id: input.parent_id,
            ancestors,
            dept_type: input.dept_type,
            name: input.name,
            name_en: input.name_en,
            sort: input.sort,
            status: input.status,
            is_system: false,
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    /// 更新部门；版本不一致返回 `Conflict`，支持移动子树。
    pub async fn update(
        &self,
        id: SnowflakeId,
        version: i64,
        input: SysDepartmentInput,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysDepartment>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        self.ensure_type(&mut tx, &input.dept_type).await?;

        let current = sqlx::query_as::<_, SysDepartmentRow>(
            "SELECT id, workspace_id, parent_id, ancestors, dept_type, name, name_en,
                    sort, status, is_system, version, created_at, updated_at
             FROM sys_departments
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(WriteResult::NotFound);
        };
        if current.version != version {
            return Ok(WriteResult::Conflict);
        }
        if current.is_system && input.parent_id != current.parent_id.map(SnowflakeId::from) {
            return Err(StoreError::Invalid(
                "system department cannot be moved".to_owned(),
            ));
        }

        if let Some(parent_id) = input.parent_id {
            if parent_id == id {
                return Err(StoreError::Invalid(
                    "department cannot be its own parent".to_owned(),
                ));
            }
            if self.subtree_contains(&mut tx, id, parent_id).await? {
                return Err(StoreError::Invalid(
                    "department cannot move under its descendant".to_owned(),
                ));
            }
        }

        let old_path = join_path(&current.ancestors, id);
        let new_ancestors = match input.parent_id {
            Some(parent_id) => {
                let parent = sqlx::query_as::<_, (i64, String)>(
                    "SELECT id, ancestors FROM sys_departments
                     WHERE workspace_id = $1 AND id = $2",
                )
                .bind(workspace_id.as_i64())
                .bind(parent_id.as_i64())
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| StoreError::Invalid("parent department not found".to_owned()))?;
                if parent.1.is_empty() {
                    parent_id.to_string()
                } else {
                    format!("{},{}", parent.1, parent.0)
                }
            }
            None => String::new(),
        };
        let new_path = join_path(&new_ancestors, id);

        if old_path != new_path {
            sqlx::query(
                "UPDATE sys_departments
                 SET ancestors = $1 || substring(ancestors from $2),
                     updated_at = now()
                 WHERE workspace_id = $3
                   AND (id = $4 OR ancestors = $5 OR ancestors LIKE $5 || ',%')",
            )
            .bind(&new_path)
            .bind(old_path.len() as i32 + 1)
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .bind(&old_path)
            .execute(&mut *tx)
            .await?;
        }

        let updated = sqlx::query(
            "UPDATE sys_departments
             SET parent_id = $1, ancestors = $2, dept_type = $3, name = $4, name_en = $5,
                 sort = $6, status = $7, version = version + 1, updated_at = now()
             WHERE workspace_id = $8 AND id = $9 AND version = $10",
        )
        .bind(input.parent_id.map(SnowflakeId::as_i64))
        .bind(&new_ancestors)
        .bind(&input.dept_type)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(input.sort)
        .bind(&input.status)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        if updated.rows_affected() != 1 {
            return Ok(WriteResult::Conflict);
        }

        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;

        Ok(WriteResult::Ok(SysDepartment {
            id,
            workspace_id,
            parent_id: input.parent_id,
            ancestors: new_ancestors,
            dept_type: input.dept_type,
            name: input.name,
            name_en: input.name_en,
            sort: input.sort,
            status: input.status,
            is_system: current.is_system,
            version: current.version + 1,
            created_at: current.created_at,
            updated_at: Utc::now(),
        }))
    }

    /// 删除部门；存在子部门或用户引用时拒绝。
    pub async fn delete(
        &self,
        id: SnowflakeId,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<()>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let row = sqlx::query_as::<_, (bool, String)>(
            "SELECT is_system, name FROM sys_departments
             WHERE workspace_id = $1 AND id = $2
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((is_system, name)) = row else {
            return Ok(WriteResult::NotFound);
        };
        if is_system {
            return Err(StoreError::Conflict(
                "system department cannot be deleted".to_owned(),
            ));
        }
        let children: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sys_departments WHERE workspace_id = $1 AND parent_id = $2",
        )
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .fetch_one(&mut *tx)
        .await?;
        if children > 0 {
            return Err(StoreError::Conflict(
                "department has child departments".to_owned(),
            ));
        }
        let users: i64 = sqlx::query_scalar("SELECT count(*) FROM sys_users WHERE dept_id = $1")
            .bind(id.as_i64())
            .fetch_one(&mut *tx)
            .await?;
        if users > 0 {
            return Err(StoreError::Conflict(
                "department is referenced by users".to_owned(),
            ));
        }

        let deleted =
            sqlx::query("DELETE FROM sys_departments WHERE workspace_id = $1 AND id = $2")
                .bind(workspace_id.as_i64())
                .bind(id.as_i64())
                .execute(&mut *tx)
                .await
                .map_err(StoreError::from_sqlx)?;
        if deleted.rows_affected() != 1 {
            return Ok(WriteResult::NotFound);
        }
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        tracing::info!(department = %name, "department deleted");
        Ok(WriteResult::Ok(()))
    }

    /// 返回部门自身及全部后代的 ID。
    pub async fn descendant_ids(
        &self,
        root_id: SnowflakeId,
    ) -> Result<Vec<SnowflakeId>, StoreError> {
        let rows = sqlx::query_scalar::<_, i64>(
            "WITH RECURSIVE subtree AS (
                 SELECT id FROM sys_departments
                 WHERE workspace_id = $1 AND id = $2
                 UNION ALL
                 SELECT dept.id
                 FROM sys_departments AS dept
                 JOIN subtree ON dept.parent_id = subtree.id
                 WHERE dept.workspace_id = $1
             )
             SELECT id FROM subtree",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(root_id.as_i64())
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SnowflakeId::from).collect())
    }

    /// 判断 `candidate` 是否位于 `root` 的子树内（含自身）。
    async fn subtree_contains(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        root: SnowflakeId,
        candidate: SnowflakeId,
    ) -> Result<bool, StoreError> {
        let exists: bool = sqlx::query_scalar(
            "WITH RECURSIVE subtree AS (
                 SELECT id FROM sys_departments
                 WHERE workspace_id = $1 AND id = $2
                 UNION ALL
                 SELECT dept.id
                 FROM sys_departments AS dept
                 JOIN subtree ON dept.parent_id = subtree.id
                 WHERE dept.workspace_id = $1
             )
             SELECT EXISTS (SELECT 1 FROM subtree WHERE id = $3)",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(root.as_i64())
        .bind(candidate.as_i64())
        .fetch_one(&mut **tx)
        .await?;
        Ok(exists)
    }

    /// 校验部门类型必须命中启用的 `sys_dept_type` 字典项。
    async fn ensure_type(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        dept_type: &str,
    ) -> Result<(), StoreError> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1
                 FROM sys_dict_items AS item
                 JOIN sys_dict_types AS dict ON dict.id = item.type_id
                 WHERE dict.workspace_id = $1
                   AND dict.code = 'sys_dept_type'
                   AND dict.status = 'active'
                   AND item.value = $2
                   AND item.status = 'active'
             )",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(dept_type)
        .fetch_one(&mut **tx)
        .await?;
        if !exists {
            return Err(StoreError::Invalid(
                "dept_type must be an active sys_dept_type item".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 把祖先前缀与当前节点拼成完整路径。
fn join_path(ancestors: &str, id: SnowflakeId) -> String {
    if ancestors.is_empty() {
        id.to_string()
    } else {
        format!("{ancestors},{id}")
    }
}

/// `sys_departments` 行映射。
#[derive(sqlx::FromRow)]
struct SysDepartmentRow {
    id: i64,
    workspace_id: i64,
    parent_id: Option<i64>,
    ancestors: String,
    dept_type: String,
    name: String,
    name_en: Option<String>,
    sort: i32,
    status: String,
    is_system: bool,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SysDepartmentRow> for SysDepartment {
    fn from(row: SysDepartmentRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            parent_id: row.parent_id.map(SnowflakeId::from),
            ancestors: row.ancestors,
            dept_type: row.dept_type,
            name: row.name,
            name_en: row.name_en,
            sort: row.sort,
            status: row.status,
            is_system: row.is_system,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
