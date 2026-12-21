# 02: 模型登记与模型类型

**What to build:** 管理员在左侧选中的连接下完成模型登记全流程：新增（模型标识、模型类型）、编辑、启停、删除；右侧模型表格按当前连接联动，支持关键字、类型、状态筛选与分页，展示类型标签与状态；模型类型来自 `model_type` 字典且只允许启用条目；模型标识连接内唯一、跨连接可重复；连接下尚有模型时删除连接被拒绝并给出可读原因。本票响应结构按规格保留 `capabilities`（统一为未知 `null`）与 `overrides`（空对象），由后续票填充。

**Blocked by:** 01

**Status:** done

- [x] 模型仓储与接口落地并登记 OpenAPI：`GET /api/v1/model/models`（连接、关键字、类型、状态筛选，分页）、`POST /api/v1/model/models`、`PUT /api/v1/model/models/{id}`（必须带 `version`）、`DELETE /api/v1/model/models/{id}`、`PUT /api/v1/model/models/{id}/status`；写操作写审计日志。
- [x] 模型类型必须是 `model_type` 字典中处于启用状态的条目，否则 400 并指明字段；模型标识 trim 后连接内唯一、跨连接可重复，冲突与乐观锁冲突返回 409。
- [x] 连接下存在模型时 `DELETE /api/v1/model/connections/{id}` 返回 409 并给出可读原因；模型删除为硬删除；停用只改状态。
- [x] 响应含 `id`、`connectionId`、`model`、`modelType`、`capabilities`（本票为 `null`）、`overrides`（空对象）、`status`、`probe`、`version` 与毫秒时间字段；接口按权限码门禁（读 `sys_model_read`，写按各自权限码）。
- [x] 管理台右侧模型区：跟随左侧选中连接刷新；模型表格展示模型标识、类型标签、状态等；关键字/类型/状态筛选与分页；「新增模型」抽屉（模型标识手填、类型下拉读 `model_type` 启用条目）、编辑、启停、删除；按钮按权限码显隐；双语文案同步。
- [x] 删除有模型的连接在页面收到 409 提示且数据不被破坏。
- [x] 仓储集成测试（本地 PostgreSQL，忽略式）覆盖模型增删改查、连接内唯一、乐观锁冲突、按连接筛选、删除连接冲突；OpenAPI 新路径与 schema 断言；前端 lint 与 build 通过。
