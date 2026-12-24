# 05: 管理台知识库页面

**What to build:** `web/` 新增由后端菜单驱动的「知识库」页面与 API 模块：知识库列表与新建 / 编辑 / 删除（含归属部门与可读范围选择）、库内多级分类树管理与对象目录同步反馈、文档列表筛选与上传、文档详情抽屉（状态 / 切片 / 实体与关系）、混合检索区、全局模型设置抽屉；权限码显隐、双语 locale、主题变量样式与统一时间格式。

**Blocked by:** 04: 知识库 HTTP 接口、权限与 OpenAPI

**Status:** done

- [x] `web/src/service/api/knowledge.ts` 类型与函数（含 XHR multipart 上传与统一信封解析），在 `web/src/service/index.ts` 重导出。
- [x] `web/src/views/knowledge/index.vue` 落地知识库列表、分类树、文档区、上传、详情抽屉（切片 / 实体 / 关系）、检索与模型设置，按钮按权限码与 `canManage` 显隐。
- [x] `web/locales/zh_CN.json` 与 `en_US.json` 同步新增 `knowledge.*` 与路由文案；时间使用统一格式化函数；颜色只用主题变量。
- [x] `pnpm lint` 与 `pnpm build` 通过。
