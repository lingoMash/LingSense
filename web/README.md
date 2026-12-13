# LingSense 管理台（web/）

基于 [nova-admin](https://github.com/chansee97/nova-admin) v0.9.18（MIT）裁剪的企业后台，技术栈为 Vue 3 + Vite 7 + TypeScript + Naive UI + Pinia + UnoCSS + alova + pro-naive-ui。

## 开发

```bash
pnpm install
pnpm dev      # http://127.0.0.1:9980
```

开发服务器把同源请求代理到 `VITE_API_TARGET`（默认 `http://127.0.0.1:8080`），覆盖 `/api`、`/healthz`、`/readyz`、`/spike`、`/metrics`、`/api-docs`。

## 构建与检查

```bash
pnpm lint     # eslint + vue-tsc --noEmit
pnpm build    # 产物 dist/，由 rust-embed 内嵌进单二进制（PLAN S10）
```

## 与后端约定

- 成功响应直接返回业务 JSON；失败返回统一信封 `{ error: { code, message, request_id, retryable } }`（PLAN §7.3）。
- 已实现 opaque token 登录：`POST /api/v1/auth/login`，受保护接口携带 `Authorization: Bearer <token>`；开发期也需要登录，默认超级管理员由后端启动引导创建。
- 菜单与按钮由 `GET /api/v1/ui/navigation` 与 `GET /api/v1/me` 下发；系统管理页面（用户、部门、角色、岗位、字典、参数、菜单）不再写死在 `staticRoutes`。
- 现有平台页面：
  - `/lingsense/status`：读取 `/healthz` 与 `/readyz`，展示版本与依赖就绪状态。
  - `/lingsense/chat`：`POST /spike/chat` 的 SSE 流式对话；临时通道，S13 正式 run SSE 上线后移除。
