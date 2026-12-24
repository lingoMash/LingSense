# 06: 全量验证与文档收尾

**What to build:** 更新 `CONTEXT.md` 领域词汇、`docs/authz.md` 权限目录与 ADR 0010；执行后端格式化、clippy、全量测试与前端 lint / build；核对菜单与权限码三处一致、locale 双语 key 对齐；在本地可用依赖（PostgreSQL / MinIO / Qdrant / Meilisearch / Memgraph / 模型连接）时按验收清单做端到端验证。

**Blocked by:** 05: 管理台知识库页面

**Status:** done

- [x] `CONTEXT.md` 增补知识库相关术语；`docs/authz.md` 增补权限码；新增 ADR 0010 记录范围锚定、对象存储归档、三组件索引与 Memgraph 无权边属性的关系节点建模。
- [x] `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿。
- [x] `cd web && pnpm lint && pnpm build` 全绿；两份 locale 的 `knowledge.*` key 对齐（各 78 项）。
- [x] 权限码在 `ToolCode`、迁移种子、`docs/authz.md` 一致；OpenAPI 路径 / Schema 断言通过。
- [x] 仓储集成测试 `crates/lingsense-store/tests/knowledge_repository.rs` 在本地 PostgreSQL 上执行通过（知识库 / 分类 / 文档 / 切片 / 设置读写、唯一与乐观锁冲突、前缀与对象键改写、级联删除）。
- [x] 本地端到端验证（真实 PostgreSQL / MinIO / Qdrant / Meilisearch / Memgraph / 模型连接，端口 8089 临时实例）：
  - 迁移成功应用（applied = 11，latestVersion = 20261222000100），所有就绪检查通过；
  - 创建知识库与多级分类后对象存储出现对应目录占位对象（零字节、键以 `/` 结尾）；
  - 上传 Markdown 文档后 worker 完成解析、切片、嵌入、全文索引与关系抽取，文档状态变为 `indexed`，详情返回切片、实体（6 个）与关系（5 条）；
  - 混合检索返回融合命中（向量与全文同时命中，RRF 分数 2/61）；
  - 分类改名后子分类前缀、文档对象键与 MinIO 中的对象 / 占位对象同步迁移；
  - 删除非空分类返回 409；删除空分类、文档与知识库后详情 404、检索为空、对象前缀清空为 0 个对象；
  - 测试知识库、文档、对象存储内容与临时超级管理员账号均已清理；验证时使用的 `BAAI/bge-m3` 嵌入模型与知识库模型设置保留在既有「硅基流动」连接下，便于直接体验（不需要可在模型管理中删除）。
- [ ] 未在真实环境逐项执行的格式：PDF / XLSX / DOCX / 图片解析分别由解析实现与单元测试覆盖（md / txt / csv / docx XML 片段），图片视觉理解与真实 PDF / XLSX 解析待配置具备视觉能力的对话模型与样例文件后人工抽验。