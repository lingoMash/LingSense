# 01: 知识库迁移、权限码与数据访问底座

**What to build:** 知识库功能的持久化与权限底座：一条新迁移建知识库 / 分类 / 文档 / 切片 / 模型设置五张表，落一级页面菜单「知识库」与全部按钮权限种子及 admin/operator 授权；注册 11 个权限码并更新权限目录文档；`lingsense-store` 新增知识库仓储（知识库、分类、文档、切片、设置）与对象存储目录占位 / 精确键 / 前缀列举能力；扩展 Qdrant 过滤检索与按过滤器删除、Meilisearch 过滤检索与设置更新 / 按过滤器删除；根级依赖统一声明知识库解析库版本。

**Blocked by:** None

**Status:** done

- [x] 新增 `20261222000100_knowledge_base.sql`：`kb_bases`、`kb_categories`、`kb_documents`、`kb_chunks`、`kb_settings` 五表（字段、唯一约束、check 约束、外键、索引、注释符合规格）；菜单「知识库」与 10 个按钮种子（ID 4194201–4194211）；admin 全量菜单、operator 页面 + `kb_read` 工具授权。
- [x] 11 个权限码加入 `ToolCode` 常量并写入 `docs/authz.md`；与迁移种子三处一致。
- [x] `repository/knowledge.rs`（或拆分）实现知识库、分类、文档、切片、设置读写：分页可读列表、唯一键与乐观锁冲突映射、删除保护（非空分类冲突、知识库级联）、分类移动前缀与文档 object_key 同步更新、文档认领（含超时回收）、完成索引替换切片、设置 upsert 与审计。
- [x] `BlobClient` 增加精确键写入、目录占位对象（键以 `/` 结尾）、按前缀列举、精确键删除；补充单元测试。
- [x] `QdrantClient::search` 支持可选过滤条件并新增按过滤器删除 points；`MeilisearchClient` 支持带过滤条件检索、更新索引设置与按过滤器删除文档；保持既有调用兼容与测试通过。
- [x] 根 `Cargo.toml` 增加 `pdf-extract`、`calamine`、`csv`、`zip`、`quick-xml` 的 workspace 依赖声明（版本集中、特性最小）。
- [x] 单元测试（路径 / 校验 / 前缀替换纯函数）；仓储集成测试（忽略式）覆盖核心读写与冲突；`cargo check` 通过。
