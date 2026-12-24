-- 模型连接代理与模型上下文窗口：供应商连接级出站代理、模型级上下文窗口大小。

-- 1. 供应商连接代理：空串表示直连（默认无需代理）；明文存库，接口只回脱敏形态。
ALTER TABLE sys_model_connections
    ADD COLUMN proxy_url text NOT NULL DEFAULT '';

ALTER TABLE sys_model_connections
    ADD CONSTRAINT sys_model_connections_proxy_url_check CHECK (
        char_length(proxy_url) <= 512
    );

COMMENT ON COLUMN sys_model_connections.proxy_url IS '出站代理地址（如 http://user:pass@host:port 或 socks5://host:port）；空串表示直连；明文存库，接口只回脱敏形态';

-- 2. 模型上下文窗口大小（Token）；为空表示未知/未配置。
ALTER TABLE sys_models
    ADD COLUMN context_window integer;

ALTER TABLE sys_models
    ADD CONSTRAINT sys_models_context_window_check CHECK (
        context_window IS NULL OR (context_window > 0 AND context_window <= 100000000)
    );

COMMENT ON COLUMN sys_models.context_window IS '模型上下文窗口大小（Token）；为空表示未知/未配置';
