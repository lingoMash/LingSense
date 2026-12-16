# LingSense Admin Console (`web/`)

An enterprise admin console trimmed from [nova-admin](https://github.com/chansee97/nova-admin) v0.9.18 (MIT). Tech stack: Vue 3, Vite 7, TypeScript, Naive UI, Pinia, UnoCSS, alova, and pro-naive-ui.

## Development

```bash
pnpm install
pnpm dev      # http://127.0.0.1:9980
```

The dev server proxies same-origin requests to `VITE_API_TARGET` (default `http://127.0.0.1:8088`) for `/api`, `/healthz`, `/readyz`, `/spike`, `/metrics`, and `/api-docs`.

## Build & Checks

```bash
pnpm lint     # eslint + vue-tsc --noEmit
pnpm build    # outputs to dist/
```

## Backend Contract

- `/api/v1` uses a unified response envelope: success `{ code, data, requestId }`, failure `{ code, error_code, message, requestId, retryable }`. `code` is the HTTP status code and `error_code` is a stable business code; the frontend maps `error.<error_code>` to localized messages. `/healthz`, `/readyz`, `/metrics`, `/api-docs`, and SSE keep their raw contract.
- Login uses an opaque token: `POST /api/v1/auth/login`; protected endpoints carry `Authorization: Bearer <token>`. Login is required in development as well; the initial super administrator is bootstrapped by the backend at startup.
- Menus and buttons are delivered by `GET /api/v1/ui/navigation` and `GET /api/v1/me`; system administration pages (users, departments, roles, positions, dictionaries, parameters, menus) are no longer hard-coded in `staticRoutes`.
- Platform pages:
  - `/lingsense/status`: reads `/healthz` and `/readyz` to show the version and dependency readiness.
  - `/lingsense/chat`: SSE streaming chat over `POST /spike/chat` (temporary channel).
