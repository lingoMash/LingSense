# 存储层与迁移骨架

来源：`crates/lingsense-store/migrations/README.md`、`migrations/20261216000100_baseline.sql`、`src/repository/param.rs`、`src/repository/mod.rs`。

## 1. 迁移文件

位置：`crates/lingsense-store/migrations/<version>_<description>.sql`

- `<version>` 单调递增且不复用（当前基线：`20261216000100_baseline.sql`）；只前进，不写回滚脚本；不要修改已应用的迁移。
- 执行：启动时 `sqlx::migrate!` 运行（`src/db.rs`），PostgreSQL advisory lock 保证多实例串行。
- 表约定：
  - 系统表统一 `sys_` 前缀；
  - 主键 `id bigint PRIMARY KEY`（雪花 ID，由应用 `IdGenerator` 生成，不用自增 / UUID）；
  - 工作区级表带 `workspace_id bigint NOT NULL`；
  - 时间列一律 `timestamptz NOT NULL DEFAULT now()`；
  - 需要乐观锁的表带 `version bigint NOT NULL DEFAULT 1`；
  - 只有引用数据范围的 domain 才建 `created_dept_id` / `created_by` / `updated_by`（引用用户/部门时 `ON DELETE SET NULL`）。
- 种子：固定 ID 并注释来源（基线头部有说明）。菜单 / 按钮 / 内置角色授权模板见基线 784–952 行：`sys_menus`（`dir` / `page` / `button`）、`sys_role_menus`、`sys_role_tools`。

## 2. Repository 结构

新文件 `crates/lingsense-store/src/repository/<name>.rs`：

```rust
use chrono::{DateTime, Utc};
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;

use super::{Repository, WriteResult, insert_audit};
use crate::db::Database;
use crate::error::StoreError;
use crate::repository::SysAuditEntry;
use crate::scope::WorkspaceScope;

/// 实体，对应 `sys_xxx`。
#[derive(Debug, Clone)]
pub struct SysXxx {
    /// ID。
    pub id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 名称。
    pub name: String,
    /// 乐观锁版本。
    pub version: i64,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

/// 创建 / 更新入参。
#[derive(Debug, Clone)]
pub struct SysXxxInput {
    /// 名称。
    pub name: String,
}

/// 数据访问。
pub struct SysXxxRepository<'a> {
    inner: Repository<'a>,
}

impl<'a> SysXxxRepository<'a> {
    /// 构造仓库。
    pub fn new(database: &'a Database, scope: &WorkspaceScope) -> Self {
        Self { inner: Repository::new(database, scope) }
    }
    // list / find / create / update / delete ...
}

/// `sys_xxx` 行映射。
#[derive(sqlx::FromRow)]
struct SysXxxRow { /* 与列同名 */ }
```

命名规则（`agents/05-coding-conventions.md` §16）：表 `sys_xxx` → `SysXxx`、`SysXxxRepository`、`SysXxxInput`；HTTP DTO 不带 `Sys` 前缀。

## 3. 读查询

```rust
pub async fn list(
    &self,
    keyword: Option<&str>,
    page: PageParams,
) -> Result<(Vec<SysXxx>, i64), StoreError> {
    let rows = sqlx::query_as::<_, SysXxxRow>(
        "SELECT id, workspace_id, name, version, created_at, updated_at
         FROM sys_xxx
         WHERE workspace_id = $1
           AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%')
         ORDER BY id DESC
         LIMIT $3 OFFSET $4",
    )
    .bind(self.inner.scope().workspace_id().as_i64())
    .bind(keyword)
    .bind(page.page_size())
    .bind(page.offset())
    .fetch_all(self.inner.pool())
    .await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sys_xxx
         WHERE workspace_id = $1
           AND ($2::text IS NULL OR name ILIKE '%' || $2 || '%')",
    )
    .bind(self.inner.scope().workspace_id().as_i64())
    .bind(keyword)
    .fetch_one(self.inner.pool())
    .await?;
    Ok((rows.into_iter().map(SysXxx::from).collect(), total))
}
```

- `self.inner.pool()`、`ids()`、`ids().next_id()`、`cache()` 都是 `pub(crate)`，只有 store 内部可用；上层模块拿不到连接池（`src/db.rs`）。
- 所有查询绑定 `workspace_id`。
- 需要行级数据范围时，在仓储方法接收 `DataScope`，实现 `DataScopeTarget` 后用 `DataScope::predicate::<T>(start)` + `.bind_data_scope(&predicate)`（见 `src/data_scope.rs` 与 `authz-tools.md`）。

## 4. 写事务模板（创建 / 更新 / 删除）

```rust
pub async fn create(
    &self,
    input: SysXxxInput,
    audit: &SysAuditEntry,
) -> Result<SysXxx, StoreError> {
    let workspace_id = self.inner.scope().workspace_id();
    let mut tx = self.inner.pool().begin().await?;
    let id = self.inner.ids().next_id();
    sqlx::query(
        "INSERT INTO sys_xxx (id, workspace_id, name, version)
         VALUES ($1, $2, $3, 1)",
    )
    .bind(id.as_i64())
    .bind(workspace_id.as_i64())
    .bind(&input.name)
    .execute(&mut *tx)
    .await
    .map_err(StoreError::from_sqlx)?;
    let audit_id = self.inner.ids().next_id();
    insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
    tx.commit().await?;
    // 返回构造好的实体
}
```

更新（乐观锁）：

```rust
let mut tx = self.inner.pool().begin().await?;
let current = sqlx::query_as::<_, SysXxxRow>(
    "SELECT ... FROM sys_xxx WHERE workspace_id = $1 AND id = $2 FOR UPDATE",
)
.bind(workspace_id.as_i64())
.bind(id.as_i64())
.fetch_optional(&mut *tx)
.await?;
let Some(current) = current else { return Ok(WriteResult::NotFound); };
if current.version != version {
    return Ok(WriteResult::Conflict);
}
sqlx::query(
    "UPDATE sys_xxx
     SET name = $1, version = version + 1, updated_at = now()
     WHERE workspace_id = $2 AND id = $3 AND version = $4",
)
.bind(&input.name)
.bind(workspace_id.as_i64())
.bind(id.as_i64())
.bind(version)
.execute(&mut *tx)
.await
.map_err(StoreError::from_sqlx)?;
let audit_id = self.inner.ids().next_id();
insert_audit(&mut tx, workspace_id, audit_id, audit).await?;
tx.commit().await?;
Ok(WriteResult::Ok(/* 更新后的实体 */))
```

删除同理：开事务 → `FOR UPDATE` 读当前行（不存在 `NotFound`）→ 条件删除 → `insert_audit` → `commit` → `WriteResult::Ok(())`。

要点（`agents/03-transactions.md`）：

- 「调用意图 → 条件写（版本乐观锁 + 范围条件）→ 审计事件」三步同事务；
- 版本不符 / 状态不允许返回 `WriteResult::Conflict`（API 映射 409），不存在返回 `WriteResult::NotFound`（404）；
- `insert_audit` 的 `detail` 不得包含密码、令牌与密钥值；
- 缓存失效放在 `tx.commit()` 之后（`src/cache.rs`；`repository/dict.rs`、`repository/menu.rs` 有示例）；无缓存的新模块跳过。

## 5. 导出与装配

- `crates/lingsense-store/src/repository/mod.rs`：加 `mod <name>;` 与 `pub use <name>::{SysXxx, SysXxxInput, SysXxxRepository};`。
- `crates/lingsense-store/src/lib.rs`：`pub use repository::{ ... };` 对外重导出。
- 无全局注册表：API 层按请求 `SysXxxRepository::new(&state.database, &scope(&principal))` 构造（`AppState` 已持有 `Database`）。

## 6. 测试

- `crates/lingsense-store/tests/repository.rs` 内的集成测试标记 `#[ignore = "需要本地 PostgreSQL"]`，跑法：

```bash
DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
  cargo test -p lingsense-store --test repository -- --ignored
```

- 纯逻辑（如 DTO 转换、校验、范围条件拼装）放模块底部 `#[cfg(test)] mod tests`，表驱动。
