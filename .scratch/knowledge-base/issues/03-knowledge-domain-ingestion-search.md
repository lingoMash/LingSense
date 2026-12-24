# 03: 知识库领域层：解析、入库流水线、混合检索与后台 worker

**What to build:** 新增 `lingsense-knowledge` crate：权限判定（`KnowledgeActor` 与归属部门 / 可读范围纯函数）、对象路径与目录同步（建库 / 建分类占位、改名 / 移动迁移、删除清理）、文档解析（md / txt / pdf / docx / csv / xlsx / xls / 图片视觉理解）、切片、入库流水线（嵌入写 Qdrant、全文写 Meilisearch、关系抽取写 Memgraph、PostgreSQL 切片替换与状态流转）、混合检索 RRF 融合与后台 worker 循环。

**Blocked by:** 01: 知识库迁移、权限码与数据访问底座；02: 模型接入层补齐图片对话与嵌入调用

**Status:** done

- [x] `lingsense-knowledge` crate 加入工作区，依赖集中于根 `Cargo.toml`。
- [x] 权限模块：构造 `KnowledgeActor`（含部门祖先链与超管 / 全量数据范围标记），实现 `can_read`、`can_manage`、`can_assign_owner_dept` 纯函数及表驱动测试。
- [x] 路径与目录同步：前缀生成、名称校验、目录占位与文档对象写入、前缀迁移与清理、分类路径重组单元测试。
- [x] 解析模块：支持规格列出的扩展名，表格转 Markdown，docx XML 段落 / 表格，解析库 panic 转错误；单元测试覆盖 md / txt / csv / docx 片段等。
- [x] 切片模块：段落聚合与长段落重叠切分，单元测试覆盖边界。
- [x] 模型解析与提示：读取全局设置、校验模型与连接启用及类型、取连接目标构造对话 / 嵌入客户端；图片描述与关系抽取提示与 JSON 解析（去代码围栏）。
- [x] 入库流水线：认领 → 下载 → 解析 → 切片 → 清理旧索引 → 嵌入与 Qdrant 写入 → Meilisearch 写入 → Memgraph 写入 → 切片替换与状态完成；失败回写脱敏错误摘要；超时卡住任务可被重新认领。
- [x] 混合检索：可读知识库集合过滤、分类子树过滤、Qdrant / Meilisearch 召回、RRF k=60 去重融合、结果补全名称与内容；依赖未启用或模型未配置返回可读错误。
- [x] worker 循环入口 `spawn_worker` 由 `lingsense-server` 启动，退出时中止。
