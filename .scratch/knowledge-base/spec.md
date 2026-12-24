# 知识库规格

Status: ready-for-agent

## Problem Statement

平台已有模型连接、对象存储、部门与权限、Qdrant / Meilisearch / Memgraph 客户端，但缺少把组织资料沉淀为可检索知识的能力：

- 无法按业务主题建立知识库与多级分类，也无法按部门控制谁能读、谁能管。
- 文档只能作为文件库的原始附件保存，不能解析、切片、向量化或全文索引，更不能抽取实体与关系。
- 对象存储里没有与知识库分类一一对应的目录，资料归档与业务目录脱节。
- 模型接入层只有对话流式与探活，还不能调用嵌入模型，也不能把图片交给视觉对话模型理解。

## Solution

- 新增一级菜单「知识库」：**多知识库**（归属部门 + 库级可读范围）→ **库内多级分类** → **文档**。
- 可读范围三档：`all`（全部）、`dept_and_children`（部门及以下）、`dept`（本部门），锚定知识库的**归属部门**（默认创建人部门、可调整）。
- 读权限 = 权限码 `kb_read` + 知识库可读范围；超管与任一角色数据范围为「全部」的用户豁免部门限制；无部门普通用户只能读 `all` 范围的知识库。
- 管理边界 = 对应权限码 + 归属部门在操作者「本部门及以下」；超管可管全部。
- 对象存储按可读名称路径**真实归档**：`knowledge/{workspaceId}/{知识库名}/{分类名/...}/`；建分类写目录占位对象，文档原始字节存入分类目录，改名/移动同步迁移，删除同步清理。
- 入库流水线（后台 worker，文档状态持久化）：读取对象 → 解析（文档 / 表格 / 图片）→ 切片 → 嵌入模型 → Qdrant 向量 + Meilisearch 全文 → 对话模型关系抽取 → Memgraph 图谱；PostgreSQL 存知识库、分类、文档、切片与设置。
- 全局知识库模型设置：从模型管理已启用的模型中选择对话模型（图片理解 / 关系抽取）与嵌入模型（向量化）。
- 混合检索（向量 + 全文 RRF 融合），按当前用户可读知识库集合过滤，可按知识库 / 分类筛选。
- 文档详情展示解析状态、切片与抽取出的实体和关系列表（不做图形化图谱画布、不做 RAG 问答）。

## User Stories

1. 作为有 `kb_read` 并经授权的成员，我想看到当前我可读的知识库列表，以便知道有哪些资料。
2. 作为部门成员，我想「本部门」范围的知识库只有归属部门成员可见，「部门及以下」范围的知识库归属部门及其所有下级部门可见，「全部」范围所有登录成员可见，以便控制敏感资料。
3. 作为超管或拥有「全部数据范围」角色的用户，我想不受部门限制看到所有知识库，以便管理全局资料。
4. 作为无部门的普通用户，我想只能看到「全部」范围的知识库，以便权限边界明确。
5. 作为拥有 `kb_create` 的用户，我想创建知识库并设置名称、描述、归属部门（默认我的部门）与可读范围，以便承接本部门资料。
6. 作为有管理权限的用户，我想调整知识库的名称、描述、归属部门与可读范围，以便组织调整后保持权限正确。
7. 作为除超管外只有管理权限码的用户，我想只能管理归属部门在本部门及以下的知识库，范围外的知识库不可见也不可改，以便部门隔离。
8. 作为有 `kb_delete` 的管理者，我想删除整个知识库并同步清理目录、文档对象、切片、向量、全文与图谱，以便资料彻底下线。
9. 作为有分类管理权限的管理者，我想在知识库内建立多级分类、重命名或移动到其他分类，以便目录结构随业务演进。
10. 作为管理者，我想删除空分类；有子分类或文档时被拒绝并收到明确提示，以便避免误删资料。
11. 作为管理者，我想删除/重命名/移动知识库或分类时，对象存储中的目录与对象同步迁移，以便存储目录始终与业务分类一一对应。
12. 作为有上传权限的管理者，我想把文档、表格或图片上传到指定分类，以便资料进入知识库。
13. 作为管理者，我想上传接口拒绝不支持的扩展名、空文件、超限文件与同分类重名文件，以便错误尽早暴露。
14. 作为管理者，我想文档上传后进入待处理状态，由后台 worker 异步解析索引，以便页面不必等待模型调用。
15. 作为成员，我想看到文档的索引状态（待处理 / 处理中 / 已索引 / 失败）与失败原因，并可对文档重新索引，以便处理异常可恢复。
16. 作为成员，我想在文档详情看到元数据、切片预览以及抽取出的实体与关系列表，以便核对解析效果。
17. 作为管理者，我想删除文档时同步清理其对象、切片、向量、全文与图谱，以便不留下孤儿数据。
18. 作为平台管理员，我想在知识库设置中选择已启用的对话模型与嵌入模型，以便所有知识库复用同一组模型。
19. 作为平台管理员，我想模型设置只接受启用状态的对应类型模型及其启用连接，以便配置错误尽早发现。
20. 作为成员，我想使用混合检索输入查询并得到融合排序的结果，结果只包含当前我可读知识库内的文档切片，以便信息不越权。
21. 作为成员，我想按知识库或分类筛选检索结果，也能看到每个结果的文档名、知识库名、分类名与内容片段，以便快速定位。
22. 作为成员，我想在检索未配置模型或依赖组件未启用时收到明确失败，而不是静默返回空结果。
23. 作为平台管理员，我想页面按钮按权限码显隐、无权限接口返回 403、越权管理返回 403 或 404，以便安全边界清晰。
24. 作为平台管理员，我想所有知识库写操作与模型设置更新都写审计日志，以便追溯。
25. 作为平台开发者，我想模型接入层以平台自有接口提供图片对话与嵌入调用，rig 依赖仍局限在 `lingsense-llm` 适配模块，以便边界不被破坏。
26. 作为平台开发者，我想路径、切片、权限判定、RRF 融合、解析等核心逻辑有单元测试，以便回归可靠。
27. 作为平台运维者，我想重启后未处理与超时卡住的任务可被 worker 继续认领，以便长流程状态由持久化驱动。
28. 作为平台用户，我想页面文案中英双语、时间按本地时区显示，以便符合平台既有展示约定。

## Implementation Decisions

### 领域与权限

- **多知识库**：`kb_bases` 记录名称（工作区内不区分大小写唯一）、描述、`owner_dept_id`（归属部门）、`read_scope`（`all` / `dept_and_children` / `dept`）与 `object_prefix`。
- **分类**：`kb_categories` 属某知识库，`parent_id` 构成多级树，`ancestors` 存祖先 ID 路径（同部门表口径），同级分类名不区分大小写唯一；分类只做目录，不单独设可读范围。
- **可读范围锚点**：归属部门（创建时默认创建人部门，可调整）。
  - `all`：任意具备 `kb_read` 的登录用户可见。
  - `dept`：查看者 `dept_id == owner_dept_id`。
  - `dept_and_children`：查看者 `dept_id` 等于 `owner_dept_id` 或在其子树内（即 `owner_dept_id` 出现在查看者部门的祖先链中）。
  - 豁免：`principal.is_super_admin()` 或 `principal.visibility().all` 视为可读全部。
  - 无部门用户：只能读 `all` 范围（除豁免）。
- **管理边界**：写操作要求对应权限码，且 `principal.is_super_admin()` 或归属部门在操作者本部门及以下（操作者部门自身的祖先链包含归属部门）。范围外管理请求：不可读按 404、可读但无权管理按 403（`details.reason = knowledge_owner_dept_exceeds_actor`）。目标归属部门同样必须在本部门及以下（超管除外）。
- **权限码**（`ToolCode`、迁移种子、`docs/authz.md` 三处一致）：
  `kb_read`、`kb_create`、`kb_update`、`kb_delete`、`kb_category_create`、`kb_category_update`、`kb_category_delete`、`kb_document_upload`、`kb_document_delete`、`kb_document_reparse`、`kb_settings_update`。
- **部门祖先链**：知识库服务按需读取 `sys_departments`（复用 `SysDepartmentRepository::find`）得到操作者部门祖先链，生成不可变 `KnowledgeActor` 后逐层下传，判定逻辑为纯函数并有单元测试。

### 迁移（`lingsense-store`）

新增迁移 `20261222000100_knowledge_base.sql`（不修改已应用迁移）：

- `kb_bases`：`id`、`workspace_id`、`name`、`description`、`owner_dept_id`（FK `ON DELETE RESTRICT`）、`read_scope`（check）、`object_prefix`、`version`、`created_dept_id` / `created_by` / `updated_by`（FK `ON DELETE SET NULL`）、`created_at`、`updated_at`；唯一约束 `(workspace_id, lower(name))`。
- `kb_categories`：`id`、`workspace_id`、`knowledge_base_id`（FK `ON DELETE CASCADE`）、`parent_id`（FK `ON DELETE RESTRICT`）、`ancestors`、`name`、`object_prefix`、`version`、公共字段；唯一约束 `(workspace_id, knowledge_base_id, coalesce(parent_id, 0), lower(name))`；名称禁止控制字符与 `/` `\`，禁止 `.` / `..`。
- `kb_documents`：`id`、`workspace_id`、`knowledge_base_id`（FK CASCADE）、`category_id`（FK RESTRICT）、`original_name`、`content_type`、`size_bytes`、`hash`（64 位小写 hex）、`object_key`、`index_status`（`pending` / `running` / `indexed` / `failed`）、`index_error`、`index_attempts`、`index_started_at`、`index_finished_at`、`char_count`、`chunk_count`、`version`、公共字段；唯一约束 `(workspace_id, category_id, lower(original_name))`。
- `kb_chunks`：`id`、`workspace_id`、`knowledge_base_id`、`category_id`、`document_id`（FK CASCADE）、`ordinal`、`content`、`char_count`、`created_at`；索引 `(workspace_id, document_id, ordinal)`。
- `kb_settings`：单工作区一行（`workspace_id` PK）、`chat_model_id` / `embedding_model_id`（FK `sys_models(id) ON DELETE SET NULL`）、`version`、`updated_by`、`updated_at`。
- 菜单与授权：一级页面菜单「知识库」/ Knowledge（`path = /knowledge`、`component = /knowledge/index.vue`、`permission = kb_read`，固定 ID `4194201`），按钮 `4194202–4194211` 覆盖全部写权限；admin 授予全部菜单，operator 授予页面并补 `kb_read` 工具授权。

### 对象存储（`lingsense-store::blob` + `lingsense-knowledge`）

- 键布局：知识库根前缀 `knowledge/{workspace_id}/{知识库名}/`；分类前缀为父前缀 + `{分类名}/`；文档对象键为所属分类前缀 + 原始文件名。
- 新增 `BlobClient` 能力：精确键写入、目录占位对象（零字节、键以 `/` 结尾，以 `Path::from(trimmed).child("")` 构造）、按前缀列举、按精确键删除。
- 建知识库 / 分类写目录占位对象；建档失败回滚占位对象。
- 知识库改名、分类改名 / 移动：列出旧前缀对象并复制到新前缀、删除旧对象与旧占位、创建新目录链占位，再在数据库事务内更新前缀与文档 `object_key`；版本冲突时尽力把对象迁回旧前缀。
- 删除知识库：数据库级联删除后清理对象前缀、Qdrant points、Meilisearch 文档与 Memgraph 节点（尽力而为并记日志）。
- 删除分类：仅允许空分类；删除后清理该目录占位对象。
- 文档删除：清理对象、向量、全文、图谱与数据库行。

### 模型接入层（`lingsense-llm`）

- `ChatRequest` 增加 `images: Vec<ChatImage>`（`media_type` + base64 数据）；三个协议适配器在存在图片时构造多模态用户消息（文本 + 图片），沿用 rig 归一化流式事件；错误与 logging 不回显图片数据。
- 新增 `build_chat_model(format, base_url, api_key, model, timeout) -> Result<Box<dyn ChatModel>, LlmError>`。
- 新增 `embed_texts(EmbeddingConfig, inputs) -> Result<Vec<Vec<f32>>, LlmError>`：
  - `openai`：`POST {base}/embeddings`，Bearer 鉴权，`{model, input}`，按 `index` 排序取 `embedding`。
  - `gemini`：`POST {base}/v1beta/models/{model}:batchEmbedContents`，`x-goog-api-key`，取 `embeddings[].values`。
  - `anthropic`：不支持嵌入，返回 `Configuration` 错误。
  - 错误信息沿用脱敏与截断约定，不暴露凭据。
- 依赖边界测试保持：新模块不使用 `rig_core`，允许清单不放宽。

### 知识领域与入库（新 crate `lingsense-knowledge`）

- 依赖 `lingsense-core`、`lingsense-store`、`lingsense-llm` 与解析库（`pdf-extract`、`calamine`、`csv`、`zip`、`quick-xml`、`base64`），不依赖 axum / sqlx 细节。
- 支持文件类型：文档 `md` / `txt` / `pdf` / `docx`；表格 `csv` / `xlsx` / `xls`；图片 `png` / `jpg` / `jpeg` / `webp` / `gif`；其他扩展名上传时拒绝。
- 解析：
  - md / txt 按 UTF-8 文本读取；pdf 用 `pdf-extract` 抽取文本；
  - docx 解压读取 `word/document.xml`，按 `w:p` 段落、`w:tbl` 行列还原为文本与 `|` 分隔表格；
  - xlsx / xls 用 `calamine`，每个 sheet 输出名称与 Markdown 表格（首行表头）；csv 用 `csv` 输出 Markdown 表格；
  - 图片经视觉对话模型生成中文描述（含图中文字与表格结构）；解析在阻塞线程池执行，并捕获解析库 panic 转为失败原因。
- 切片：按段落聚合，目标上限约 800 字符；超长段落滑动切分并保留 100 字符重叠；空白切片丢弃。
- 入库流水线：认领待处理文档（`pending`，或 `running` 超过 30 分钟的超时任务）→ 读取对象 → 解析 → 切片 → 清理该文档旧索引 → 嵌入并写 Qdrant（集合 `kb_{workspace_id}`，不存在时按首条向量维度创建 Cosine 集合）→ 写 Meilisearch（索引 `kb_chunks`，`filterableAttributes = workspace_id / knowledge_base_id / category_id / document_id`）→ 对话模型抽取 JSON 实体关系写 Memgraph（实体节点 `KbEntity`；关系以独立节点 `KbRelation` 保存类型与说明，并用无属性的 `KB_RELATION_FROM` / `KB_RELATION_TO` 连线连接两端实体，兼容 Memgraph 默认禁用边属性）→ 同事务替换切片并标记 `indexed`。
- 任一步失败：文档标记 `failed` 并写入脱敏截断后的错误摘要；不删除原始对象，可重新索引。
- 关系抽取输入截断至 12,000 字符，要求模型返回 `{entities:[{name,type,description}], relations:[{source,type,target,description}]}`；解析失败视为入库失败；缺失端点实体补为「未分类」。
- 检索：`hybrid_search` 用嵌入模型向量化查询，Qdrant 按 `knowledge_base_id IN (...)` + 可选 `category_id IN (...)` 过滤，Meilisearch 用相同过滤串；两路各取 topK 后按 RRF（k = 60）融合，按 chunk id 去重；结果附带 PostgreSQL 中的文档 / 知识库 / 分类名称与切片内容。
- worker 由 `lingsense-server` 启动后循环轮询（约 2 秒间隔），每轮处理一个待处理文档；关闭时中止任务。

### HTTP 接口与权限（`lingsense-api`）

前缀 `/api/v1/knowledge`，全部走统一信封、请求/响应 camelCase、时间为毫秒时间戳、ID 为字符串：

- `GET /bases`（`kb_read`）：当前用户可读知识库分页列表（关键字），含 `ownerDeptId` / `ownerDeptName` / `readScope` / `canManage` / `categoryCount` / `documentCount` / `objectPrefix` / `version` / 时间。
- `POST /bases`（`kb_create`）：创建知识库；`ownerDeptId` 默认操作者部门（无部门时必填），`readScope` 必填三档之一。
- `PUT /bases/{id}`（`kb_update`）：更新名称 / 描述 / 归属部门 / 可读范围，必须带 `version`。
- `DELETE /bases/{id}`（`kb_delete`）：删除知识库并级联清理。
- `GET /bases/{id}/categories`（`kb_read`）：分类平铺列表（含 `parentId` / `ancestors` / `objectPrefix` / 版本与时间）。
- `POST /bases/{id}/categories`（`kb_category_create`）：创建分类（名称、可选 `parentId`）。
- `PUT /categories/{id}`（`kb_category_update`）：重命名 / 移动分类（名称、`parentId`、`version`）。
- `DELETE /categories/{id}`（`kb_category_delete`）：删除空分类，非空返回 409。
- `GET /bases/{id}/documents`（`kb_read`）：文档分页列表，支持 `categoryId`（含子分类）、`keyword`、`status` 筛选。
- `POST /documents?categoryId={id}`（`kb_document_upload`）：multipart 单文件上传；校验扩展名、大小、空文件、同分类重名；上传对象后落库为 `pending`。
- `GET /documents/{id}`（`kb_read`）：文档详情，含切片列表与图谱实体 / 关系（Memgraph 未启用或查询失败时图谱字段为空数组并可带说明）。
- `DELETE /documents/{id}`（`kb_document_delete`）：删除文档并清理各存储。
- `POST /documents/{id}/reparse`（`kb_document_reparse`）：重置为 `pending` 并清空错误，等待 worker 重新处理。
- `GET /settings`（`kb_read`）：全局知识库模型设置（`chatModelId` / `embeddingModelId` / `version` / `updatedAt`，未配置时字段为空、`version = 0`）。
- `GET /model-options`（`kb_read`）：可选的启用模型，分 `chatModels` 与 `embeddingModels`（含连接名与模型标识）。
- `GET /dept-options`（`kb_read`）：启用部门平铺列表（`id` / `parentId` / `name`），供归属部门选择。
- `PUT /settings`（`kb_settings_update`）：选择对话模型与嵌入模型；校验模型启用、连接启用、类型匹配；不存在设置行时创建（`version = 0`）。
- `POST /search`（`kb_read`）：`{ query, knowledgeBaseId?, categoryId?, topK? }`；按可读知识库集合与可选筛选计算命中；`topK` 默认 10、范围 1–50；返回融合结果列表。

错误映射：校验失败 400（含 `details.field`）、越权 403（含 `details.reason`）、不可见或不存在 404、版本/重名/删除非空分类冲突 409；向量/搜索/模型/图谱未启用或未配置返回 400 并附 `details.reason`（`knowledge_models_not_configured` / `vector_store_disabled` / `search_store_disabled` / `graph_store_disabled`）；上游模型失败返回 502（`upstream_error`）。

OpenAPI 登记全部新路径与 schema，并在 `openapi.rs` 测试中断言。`AppState` 不新增字段；worker 在 `lingsense-server` 启动时按现有 `database / blob / vector / search / graph` 构造并 spawn。

### 管理台前端（`web/`）

- 新增一级菜单「知识库」，路由 `/knowledge`，由迁移菜单种子驱动。
- 页面分区：
  - 知识库列表（卡片或左侧栏）：名称、归属部门、可读范围标签、分类/文档计数、可管理标识；支持搜索、新建、编辑、删除（仅 `canManage` 与对应权限码可见）。
  - 选中知识库后：分类树（多级、可新建 / 重命名 / 移动 / 删除空分类）+ 文档区（按分类与关键字筛选的分页表格：文件名、分类、大小、状态标签、时间、操作）。
  - 文档上传：选择目标分类后上传（multipart XHR，复用统一信封解析）；成功后刷新列表。
  - 文档详情抽屉：元数据、状态与错误、切片预览列表、实体列表与关系列表。
  - 检索抽屉或页签：输入查询，可选知识库 / 分类 / topK，展示融合命中的文档、分类、知识库与内容片段。
  - 模型设置抽屉：对话模型与嵌入模型下拉（读取 `/model-options`），保存带 `version`。
- 权限码显隐与后端一致；中英双语 `knowledge.*` 命名空间同步两份 locale；时间用统一格式化函数；颜色只用主题 CSS 变量。
- API 模块 `web/src/service/api/knowledge.ts` 并在 `web/src/service/index.ts` 重导出；上传使用 XHR + `FormData` 并解析统一信封。

## Testing Decisions

- 好测试只验证对外行为：给定输入与模拟依赖，断言输出、状态与越权结果，不绑定内部实现细节。
- 单元测试（各模块内表驱动）：
  - 权限判定：`KnowledgeActor::can_read` 对三档范围、子树、无部门、超管 / 全量数据范围豁免；`can_manage` 对本部门及以下 / 范围外 / 超管。
  - 对象路径：知识库 / 分类前缀计算、名称校验（非法字符、`.`/`..`、超长）、分类移动后的前缀替换。
  - 切片：段落聚合、长段落重叠、空白丢弃。
  - RRF 融合：去重、排序、k=60 计分。
  - 解析：md / txt / csv 文本；docx 表格段落 XML 片段；xlsx 最小工作簿（若构造成本低）；图片走模型路径在集成测试覆盖。
  - LLM：`ChatRequest` 图片请求体断言（wiremock）；`embed_texts` 的 openai / gemini 成功与错误路径、anthropic 不支持报错。
- 仓储集成测试（`crates/lingsense-store/tests/repository.rs`，本地 PostgreSQL，`#[ignore]`）：知识库增删改查、重名冲突、乐观锁、分类树唯一约束与移动前缀更新、文档唯一约束、切片替换、设置 upsert。
- API 层：OpenAPI 断言新路径与 schema；纯函数（如搜索请求校验、模型选项筛选）单元测试；不新增数据库级 HTTP 测试框架。
- 前端：`pnpm lint` 与 `pnpm build` 加两份 locale key 对齐检查；手工验收覆盖新建知识库、范围切换后不同部门账号可见性、分类与对象目录同步、上传后状态变已索引、文档详情实体关系、混合检索与权限过滤。
- 提交门禁：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`；前端 `pnpm lint`、`pnpm build`。失败不得标记完成。

## Out of Scope

- 基于知识库的 RAG 对话问答、Agent 工具调用。
- 图形化知识图谱画布与可视化布局依赖。
- 重排模型（rerank）适配与检索重排。
- OCR 引擎或本地视觉模型；图片理解只经视觉对话模型。
- 文档在线编辑、版本管理、增量解析、同名文件版本历史。
- 每个知识库独立模型设置；跨工作区检索。
- 定时重建索引、批量导入目录（Zip / 文件夹上传）。
- 对象存储历史版本清理策略与孤儿数据巡检任务。

## Further Notes

- 术语与决策：`CONTEXT.md` 增补知识库、分类、可读范围、归属部门、切片、关系抽取等词汇；见 `docs/adr/0010-knowledge-base-scope-and-storage.md`。
- 权限目录 `docs/authz.md` 增补知识库权限码行。
- 依赖新增集中在根 `Cargo.toml`：版本精确锁定 `pdf-extract 0.12.1`、`calamine 0.39.0`、`csv 1.4.0`、`zip 9.9.0`（仅 deflate）、`quick-xml 0.42.0`。
- 所有时间列 `timestamptz`，对外毫秒时间戳；错误文案沿用现有 `ErrorCode`，不新增后端错误码。
- 本地端到端验证说明：验证时在既有「硅基流动」连接下新增了嵌入模型 `BAAI/bge-m3` 并保存了全局知识库模型设置；测试知识库、文档、对象与临时测试账号均已清理，若不需要该嵌入模型可在模型管理中删除。
