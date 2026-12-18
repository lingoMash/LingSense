# LingSense 管理控制台：Node 构建静态资源，Nginx 托管静态文件并反向代理后端。

FROM node:20-slim AS builder
WORKDIR /app

# 与开发机一致的 pnpm 主版本（锁文件 v9.0）。
RUN npm install -g pnpm@10.24.0

# .npmrc 含 shamefully-hoist 等关键安装选项，必须与依赖清单一起进构建层。
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml .npmrc ./
RUN --mount=type=cache,id=pnpm,target=/pnpm/store pnpm install --frozen-lockfile

COPY . .
RUN pnpm run build

FROM nginx:1.27-alpine AS runtime

RUN rm -rf /usr/share/nginx/html/*
COPY --from=builder /app/dist /usr/share/nginx/html
COPY docker/nginx.conf /etc/nginx/conf.d/default.conf

EXPOSE 80

HEALTHCHECK --interval=10s --timeout=3s --start-period=5s --retries=6 \
  CMD wget -qO- http://127.0.0.1/healthz >/dev/null 2>&1 || exit 1
