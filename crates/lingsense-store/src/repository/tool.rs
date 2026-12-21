//! 工具定义：管理端注册 / 启停、分页查询与代码注册表启动对账。

use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;
use serde_json::{Value, json};

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 工具来源：代码注册表内置工具。
pub const TOOL_SOURCE_BUILTIN: &str = "builtin";
/// 工具来源：管理端手工注册。
pub const TOOL_SOURCE_MANUAL: &str = "manual";
/// 工具来源：暴露 `api` 通道的业务脚本自动登记。
pub const TOOL_SOURCE_SCRIPT: &str = "script";
/// 工具状态：启用。
pub const TOOL_STATUS_ACTIVE: &str = "active";
/// 工具状态：停用。
pub const TOOL_STATUS_DISABLED: &str = "disabled";

/// 工具定义实体，对应 `sys_tools`。
#[derive(Debug, Clone)]
pub struct SysTool {
    /// 工具主键。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 工具 ID（工作区内唯一的调用名称）。
    pub code: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 中文描述。
    pub description: String,
    /// 英文描述。
    pub description_en: Option<String>,
    /// 参数 JSON Schema。
    pub parameters: Value,
    /// 来源：builtin / manual / script。
    pub source: String,
    /// 状态：active / disabled。
    pub status: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 工具注册 / 对账入参。
#[derive(Debug, Clone)]
pub struct SysToolInput {
    /// 工具 ID。
    pub code: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 中文描述。
    pub description: String,
    /// 英文描述。
    pub description_en: Option<String>,
    /// 参数 JSON Schema。
    pub parameters: Value,
    /// 来源：builtin / manual / script。
    pub source: String,
}

/// 启动对账结果统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SysToolReconcile {
    /// 新补登的内置工具数量。
    pub registered: usize,
    /// 定义有更新并同步的内置工具数量。
    pub updated: usize,
    /// 代码注册表已不存在而被停用的工具数量。
    pub disabled: usize,
}

/// 工具功能分组统计。
///
/// 分组键取工具 ID 第一个 `_` 之前的前缀（如 `user_list` → `user`），
/// 无前缀的工具归入 `other`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysToolGroupStat {
    /// 功能分组键。
    pub group: String,
    /// 工具总数。
    pub total: i64,
    /// 启用数量。
    pub active: i64,
    /// 停用数量。
    pub disabled: i64,
}

/// 工具定义数据访问。
pub struct SysToolRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysToolRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self {
            inner: Repository::new(database, scope),
        }
    }

    /// 分页查询工具；关键字匹配工具 ID、名称与描述。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
        page: PageParams,
    ) -> Result<(Vec<SysTool>, i64), StoreError> {
        let workspace_id = self.inner.scope().workspace_id().as_i64();
        let rows = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%'
                    OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             ORDER BY created_at DESC, id DESC
             LIMIT $4 OFFSET $5",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(status)
        .bind(page.page_size())
        .bind(page.offset())
        .fetch_all(self.inner.pool())
        .await?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM sys_tools
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%'
                    OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)",
        )
        .bind(workspace_id)
        .bind(keyword)
        .bind(status)
        .fetch_one(self.inner.pool())
        .await?;
        Ok((rows.into_iter().map(SysTool::from).collect(), total))
    }

    /// 按 ID 读取工具定义。
    pub async fn find(&self, id: SnowflakeId) -> Result<Option<SysTool>, StoreError> {
        let row = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(id.as_i64())
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysTool::from))
    }

    /// 按工具 ID（调用名称）读取工具定义。
    pub async fn find_by_code(&self, code: &str) -> Result<Option<SysTool>, StoreError> {
        let row = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1 AND code = $2",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(code)
        .fetch_optional(self.inner.pool())
        .await?;
        Ok(row.map(SysTool::from))
    }

    /// 读取满足过滤条件的全部工具（不分页），按工具 ID 排序，用于树型分组展示。
    pub async fn list_filtered(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<SysTool>, StoreError> {
        let rows = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%'
                    OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             ORDER BY code, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(status)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysTool::from).collect())
    }

    /// 读取当前工作区全部启用的工具，按工具 ID 排序。
    pub async fn list_enabled(&self) -> Result<Vec<SysTool>, StoreError> {
        let rows = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1 AND status = $2
             ORDER BY code, id",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(TOOL_STATUS_ACTIVE)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysTool::from).collect())
    }

    /// 按功能分组统计工具数量；关键字与状态过滤口径与列表查询一致。
    pub async fn stats(
        &self,
        keyword: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<SysToolGroupStat>, StoreError> {
        let rows = sqlx::query_as::<_, SysToolGroupStatRow>(
            "SELECT CASE
                        WHEN strpos(code, '_') > 1 THEN split_part(code, '_', 1)
                        ELSE 'other'
                    END AS group_key,
                    count(*) AS total,
                    count(*) FILTER (WHERE status = 'active') AS active,
                    count(*) FILTER (WHERE status = 'disabled') AS disabled
             FROM sys_tools
             WHERE workspace_id = $1
               AND ($2::text IS NULL OR code ILIKE '%' || $2 || '%'
                    OR name ILIKE '%' || $2 || '%'
                    OR description ILIKE '%' || $2 || '%')
               AND ($3::text IS NULL OR status = $3)
             GROUP BY group_key
             ORDER BY total DESC, group_key ASC",
        )
        .bind(self.inner.scope().workspace_id().as_i64())
        .bind(keyword)
        .bind(status)
        .fetch_all(self.inner.pool())
        .await?;
        Ok(rows.into_iter().map(SysToolGroupStat::from).collect())
    }

    /// 注册工具，并在同一事务内写审计。
    pub async fn create(
        &self,
        input: SysToolInput,
        audit: &SysAuditEntry,
    ) -> Result<SysTool, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let id = self.inner.ids().next_id();
        let row = sqlx::query_as::<_, SysToolRow>(
            "INSERT INTO sys_tools
                 (id, workspace_id, code, name, name_en, description, description_en,
                  parameters, source, status, version)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'active', 1)
             RETURNING id, workspace_id, code, name, name_en, description, description_en,
                       parameters, source, status, version, created_at, updated_at",
        )
        .bind(id.as_i64())
        .bind(workspace_id.as_i64())
        .bind(&input.code)
        .bind(&input.name)
        .bind(input.name_en.as_deref())
        .bind(&input.description)
        .bind(input.description_en.as_deref())
        .bind(&input.parameters)
        .bind(&input.source)
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(SysTool::from(row))
    }

    /// 启用 / 停用工具；版本乐观锁 + 审计在同一事务内完成。
    pub async fn update_status(
        &self,
        id: SnowflakeId,
        version: i64,
        status: &str,
        audit: &SysAuditEntry,
    ) -> Result<WriteResult<SysTool>, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let updated = sqlx::query_as::<_, SysToolRow>(
            "UPDATE sys_tools
             SET status = $1, version = version + 1, updated_at = now()
             WHERE workspace_id = $2 AND id = $3 AND version = $4
             RETURNING id, workspace_id, code, name, name_en, description, description_en,
                       parameters, source, status, version, created_at, updated_at",
        )
        .bind(status)
        .bind(workspace_id.as_i64())
        .bind(id.as_i64())
        .bind(version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::from_sqlx)?;
        let Some(row) = updated else {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM sys_tools WHERE workspace_id = $1 AND id = $2)",
            )
            .bind(workspace_id.as_i64())
            .bind(id.as_i64())
            .fetch_one(&mut *tx)
            .await?;
            return Ok(if exists {
                WriteResult::Conflict
            } else {
                WriteResult::NotFound
            });
        };
        let audit_id = self.inner.ids().next_id();
        insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
        tx.commit().await?;
        Ok(WriteResult::Ok(SysTool::from(row)))
    }

    /// 启动对账：比对代码注册表与持久化内置工具。
    ///
    /// - 代码有库无：补登为启用，不产生授权；
    /// - 代码有库有：定义字段变化时同步，保留既有启用 / 停用状态；
    /// - 库有代码无（仅 builtin）：停用；
    /// - manual 来源工具不参与对账；代码与手工工具 ID 冲突时返回冲突错误。
    pub async fn reconcile_builtin(
        &self,
        definitions: &[SysToolInput],
    ) -> Result<SysToolReconcile, StoreError> {
        self.reconcile_source(TOOL_SOURCE_BUILTIN, definitions, true)
            .await
    }

    /// 对账脚本工具：补登缺失项、同步定义变更、停用已下线项；与其它来源重名时跳过该定义。
    pub async fn reconcile_scripts(
        &self,
        definitions: &[SysToolInput],
    ) -> Result<SysToolReconcile, StoreError> {
        self.reconcile_source(TOOL_SOURCE_SCRIPT, definitions, false)
            .await
    }

    async fn reconcile_source(
        &self,
        source: &str,
        definitions: &[SysToolInput],
        reject_foreign: bool,
    ) -> Result<SysToolReconcile, StoreError> {
        let workspace_id = self.inner.scope().workspace_id();
        let mut tx = self.inner.pool().begin().await?;
        let existing = sqlx::query_as::<_, SysToolRow>(
            "SELECT id, workspace_id, code, name, name_en, description, description_en,
                    parameters, source, status, version, created_at, updated_at
             FROM sys_tools
             WHERE workspace_id = $1
             ORDER BY id
             FOR UPDATE",
        )
        .bind(workspace_id.as_i64())
        .fetch_all(&mut *tx)
        .await?;
        let mut summary = SysToolReconcile::default();
        let mut seen_codes = Vec::with_capacity(definitions.len());

        for definition in definitions {
            seen_codes.push(definition.code.as_str());
            let current = existing.iter().find(|row| row.code == definition.code);
            match current {
                None => {
                    let id = self.inner.ids().next_id();
                    sqlx::query(
                        "INSERT INTO sys_tools
                             (id, workspace_id, code, name, name_en, description, description_en,
                              parameters, source, status, version)
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'active', 1)",
                    )
                    .bind(id.as_i64())
                    .bind(workspace_id.as_i64())
                    .bind(&definition.code)
                    .bind(&definition.name)
                    .bind(definition.name_en.as_deref())
                    .bind(&definition.description)
                    .bind(definition.description_en.as_deref())
                    .bind(&definition.parameters)
                    .bind(source)
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::from_sqlx)?;
                    self.audit_reconcile(&mut tx, &definition.code, "register")
                        .await?;
                    summary.registered += 1;
                }
                Some(row) if row.source != source => {
                    if reject_foreign {
                        return Err(StoreError::Conflict(
                            "tool code is already registered manually".to_owned(),
                        ));
                    }
                }
                Some(row) => {
                    let changed = row.name != definition.name
                        || row.name_en != definition.name_en
                        || row.description != definition.description
                        || row.description_en != definition.description_en
                        || row.parameters != definition.parameters;
                    if changed {
                        sqlx::query(
                            "UPDATE sys_tools
                             SET name = $1, name_en = $2, description = $3, description_en = $4,
                                 parameters = $5, version = version + 1, updated_at = now()
                             WHERE workspace_id = $6 AND id = $7",
                        )
                        .bind(&definition.name)
                        .bind(definition.name_en.as_deref())
                        .bind(&definition.description)
                        .bind(definition.description_en.as_deref())
                        .bind(&definition.parameters)
                        .bind(workspace_id.as_i64())
                        .bind(row.id)
                        .execute(&mut *tx)
                        .await
                        .map_err(StoreError::from_sqlx)?;
                        self.audit_reconcile(&mut tx, &definition.code, "update")
                            .await?;
                        summary.updated += 1;
                    }
                }
            }
        }

        for row in &existing {
            if row.source != source
                || row.status == TOOL_STATUS_DISABLED
                || seen_codes.contains(&row.code.as_str())
            {
                continue;
            }
            sqlx::query(
                "UPDATE sys_tools
                 SET status = $1, version = version + 1, updated_at = now()
                 WHERE workspace_id = $2 AND id = $3",
            )
            .bind(TOOL_STATUS_DISABLED)
            .bind(workspace_id.as_i64())
            .bind(row.id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from_sqlx)?;
            self.audit_reconcile(&mut tx, &row.code, "disable").await?;
            summary.disabled += 1;
        }

        tx.commit().await?;
        Ok(summary)
    }

    async fn audit_reconcile(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        code: &str,
        event: &str,
    ) -> Result<(), StoreError> {
        let entry = SysAuditEntry::new("system", "system.tool.reconcile")
            .target(format!("tool:{code}"))
            .detail(json!({ "code": code, "event": event }));
        let audit_id = self.inner.ids().next_id();
        insert_audit(tx, self.inner.scope().workspace_id(), audit_id, &entry).await
    }
}

/// `sys_tools` 行映射。
#[derive(sqlx::FromRow)]
struct SysToolRow {
    id: i64,
    workspace_id: i64,
    code: String,
    name: String,
    name_en: Option<String>,
    description: String,
    description_en: Option<String>,
    parameters: Value,
    source: String,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// 功能分组统计行映射。
#[derive(sqlx::FromRow)]
struct SysToolGroupStatRow {
    group_key: String,
    total: i64,
    active: i64,
    disabled: i64,
}

impl From<SysToolGroupStatRow> for SysToolGroupStat {
    fn from(row: SysToolGroupStatRow) -> Self {
        Self {
            group: row.group_key,
            total: row.total,
            active: row.active,
            disabled: row.disabled,
        }
    }
}

impl From<SysToolRow> for SysTool {
    fn from(row: SysToolRow) -> Self {
        Self {
            id: SnowflakeId::from(row.id),
            workspace_id: SnowflakeId::from(row.workspace_id),
            code: row.code,
            name: row.name,
            name_en: row.name_en,
            description: row.description,
            description_en: row.description_en,
            parameters: row.parameters,
            source: row.source,
            status: row.status,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
