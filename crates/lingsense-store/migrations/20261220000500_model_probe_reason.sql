-- 模型探活原因分类：连接与模型最近一次探活的原因分类（稳定枚举，可达时为空）。
-- 取值：auth_failed / endpoint_unreachable / timeout / model_not_found / protocol_error / unsupported / other。

ALTER TABLE sys_model_connections
    ADD COLUMN probe_reason text,
    ADD CONSTRAINT sys_model_connections_probe_reason_check CHECK (
        probe_reason IS NULL
        OR probe_reason IN (
            'auth_failed', 'endpoint_unreachable', 'timeout', 'model_not_found',
            'protocol_error', 'unsupported', 'other'
        )
    );

COMMENT ON COLUMN sys_model_connections.probe_reason IS '最近一次探活原因分类（稳定枚举；可达时为空）';

ALTER TABLE sys_models
    ADD COLUMN probe_reason text,
    ADD CONSTRAINT sys_models_probe_reason_check CHECK (
        probe_reason IS NULL
        OR probe_reason IN (
            'auth_failed', 'endpoint_unreachable', 'timeout', 'model_not_found',
            'protocol_error', 'unsupported', 'other'
        )
    );

COMMENT ON COLUMN sys_models.probe_reason IS '最近一次探活原因分类（稳定枚举；可达时为空）';
