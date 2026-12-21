# 请求层、响应信封与错误文案

来源：`web/src/service/http/{alova,handle,index,config}.ts`、`web/src/service/api/query.ts`、`web/src/typings/service.d.ts`。

## 1. 请求实例（alova）

- 实例在 `web/src/service/http/index.ts`：`baseURL = import.meta.env.VITE_API_BASE_URL ?? ''`（同源；开发期由 Vite 代理 `/api` 等路径到 `VITE_API_TARGET`，默认 `http://127.0.0.1:8088`，配置见 `web/vite.config.ts`）。
- `beforeRequest`（`alova.ts` 71–83 行）自动注入：
  - `Authorization: Bearer <local.get('accessToken')>`；
  - `Accept-Language: en-US`（`lang === 'enUS'`）否则 `zh-CN`；
  - 所有 `/api/v1/` 路径在 `meta.encrypt !== false` 时自动做 SM2 + SM4 + SM3 加密（未配置公钥时明文）；单请求关闭用 `{ meta: { encrypt: false } }`。
- 单请求选项：`meta.encrypt = false` 明文、`meta.silent = true` 不弹错误提示、`meta.isBlob = true` 返回 Blob。
- `cacheFor: null`、`shareRequest: false`：不做请求缓存与共享。

## 2. 响应处理与返回结构

`responded.onSuccess`：

- 非 2xx：`handleResponseError` 解析错误信封并返回失败结果（默认会 `window.$message.error`，`silent` 时由调用方自己处理）；
- 2xx 且响应体是错误信封（如 `202 approval_required`）：按失败处理；
- 2xx 正常：`unwrapSuccess` 拆掉 `{ code, data, requestId }` 信封，`data` 即业务数据。

因此所有 API 函数签名是：

```ts
request.Get<Service.ResponseResult<XxxRecord>>('/api/v1/...')
```

页面拿到的结果形如 `{ isSuccess, data, errorType, code, message, requestId }`（类型见 `Service.ResponseResult<T>`，`web/src/typings/service.d.ts`）：

```ts
const { isSuccess, data } = await fetchDictTypes({ filters: { keyword } })
if (isSuccess && data)
  types.value = data.items
```

页面不要自己判断 HTTP 状态码或解包 `{ code, data }`。

## 3. 错误文案解析顺序

`handle.ts` 的 `resolveMessage`：

1. `error.<error_code>` 命中（两份 locale 中存在该键）→ 用前端本地化文案；
2. 中文环境（`zhCN`）且有后端 `message` → 用后端中文 message；
3. `http.<status>` 命中 → 用状态码文案；
4. 回退 `http.defaultTip`。

新增后端错误码时，除了后端 `ErrorCode` / `i18n.rs`，记得在 `web/locales/zh_CN.json`、`en_US.json` 加 `error.<error_code>`。

统一错误结构 `Service.RequestError`：`{ errorType, code, message, requestId?, data? }`；401 且 `error_code` 为 `unauthorized` 时由 `http/auth-redirect.ts` 清本地会话并跳转登录。

## 4. 分页与查询参数

`web/src/service/api/query.ts`：

```ts
const { data } = await fetchUsers({ page: 1, pageSize: 20, filters: { keyword, status: 'active' } })
// GET /api/v1/system/users?page=1&pageSize=20&keyword=...&status=active
```

- `ListQuery = { page?, pageSize?, filters? }`；`toListParams` 丢弃 `undefined` / `null` / 空串并 trim 字符串，`pageSize` 上限 100，`page` 最小 1。
- 后端返回 `PageResult<T> = { items, total, page, pageSize }`（定义在 `system.ts`）。
- 只读数据（如字典项）可返回数组，直接取 `data`。

## 5. 原生 fetch 例外

只有单请求选项覆盖不了的特殊接口才用 `fetch`（参考 `web/src/service/api/lingsense.ts` 的 `generateScriptScaffold`、`saveScriptFiles`、`streamSpikeChat`）：需要手动带 `Authorization` 与 `Accept-Language` 头，并用 `toRequestError(status, body)` + `showError` / `handleUnauthorized` 复用统一错误处理。普通 JSON CRUD 一律走 `request`。

## 6. 类型约定

- 新 API 契约类型直接写在 `service/api/<module>.ts` 里并导出（`XxxRecord` / `XxxPayload` / `XxxBrief` / `XxxResult`）；`typings/api/*.d.ts`、`typings/entities/*.d.ts` 是历史残留，新功能不放那里。
- `typings/global.d.ts` 里 `Storage.Local` 用于 `local.set/get` 的 key 类型。
- `typings/auto-imports.d.ts`、`typings/components.d.ts` 由 `build/plugins.ts` 自动生成，不要手改。
