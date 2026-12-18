# LingSense 后端镜像：Rust 工作区构建 lingsense-server，运行期只保留二进制、配置与脚本。

FROM rust:1.100.0-slim-bookworm AS builder
WORKDIR /src

ENV CARGO_PROFILE_RELEASE_STRIP=symbols

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

# 依赖下载与 target 走 BuildKit 缓存，源码变更时无需重复编译依赖。
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p lingsense-server \
    && cp target/release/lingsense /tmp/lingsense

FROM debian:bookworm-slim AS runtime

# curl 供容器健康检查使用；ca-certificates 供出站 HTTPS（模型接入等）使用。
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --home-dir /app --create-home --shell /usr/sbin/nologin lingsense

WORKDIR /app

COPY --from=builder --chown=lingsense:lingsense /tmp/lingsense /app/lingsense
COPY --chown=lingsense:lingsense config ./config
COPY --chown=lingsense:lingsense scripts ./scripts

USER lingsense

EXPOSE 8088

HEALTHCHECK --interval=10s --timeout=3s --start-period=20s --retries=12 \
  CMD curl -fsS http://127.0.0.1:8088/healthz || exit 1

ENTRYPOINT ["/app/lingsense"]
