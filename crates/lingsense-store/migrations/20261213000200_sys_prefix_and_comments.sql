-- 平台系统表统一改为 `sys_` 前缀，并补齐表与列注释。
--
-- 约定：
-- - 系统表一律 `sys_` 前缀，与后续业务表区分；新表沿用同一约定。
-- - 表 / 列注释与 `crates/lingsense-store/src/repository` 下的实体文档保持一致。
-- - 本迁移只做重命名与注释，不改列定义；迁移只前进、不回滚。

ALTER TABLE workspaces RENAME TO sys_workspaces;
ALTER TABLE users RENAME TO sys_users;
ALTER TABLE memberships RENAME TO sys_memberships;
ALTER TABLE api_keys RENAME TO sys_api_keys;
ALTER TABLE audit_logs RENAME TO sys_audit_logs;
ALTER TABLE idempotency_keys RENAME TO sys_idempotency_keys;
ALTER TABLE platform_state RENAME TO sys_platform_state;
ALTER TABLE quotas RENAME TO sys_quotas;
ALTER TABLE usage_records RENAME TO sys_usage_records;
ALTER TABLE tool_kv RENAME TO sys_tool_kv;

COMMENT ON TABLE sys_workspaces IS '工作区；MVP 单工作区，ID 与 WorkspaceScope::bootstrap() 一致';
COMMENT ON COLUMN sys_workspaces.id IS '工作区 ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_workspaces.name IS '工作区名称';
COMMENT ON COLUMN sys_workspaces.settings IS '工作区设置 JSON（默认时区等）';
COMMENT ON COLUMN sys_workspaces.authz_version IS '授权版本，组织或权限变更时递增';
COMMENT ON COLUMN sys_workspaces.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_workspaces.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_users IS '部署内唯一用户身份；不按工作区复制，归属关系由 sys_memberships 表达';
COMMENT ON COLUMN sys_users.id IS '用户 ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_users.email IS '登录邮箱，大小写不敏感唯一';
COMMENT ON COLUMN sys_users.password_hash IS 'argon2 口令散列';
COMMENT ON COLUMN sys_users.status IS '用户状态，默认 active';
COMMENT ON COLUMN sys_users.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_users.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_memberships IS '工作区成员归属与角色';
COMMENT ON COLUMN sys_memberships.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_memberships.user_id IS '用户';
COMMENT ON COLUMN sys_memberships.role IS '角色：admin / operator / member / viewer';
COMMENT ON COLUMN sys_memberships.scopes_json IS '附加权限范围 JSON';
COMMENT ON COLUMN sys_memberships.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_memberships.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_api_keys IS 'API Key；只存哈希，不存明文';
COMMENT ON COLUMN sys_api_keys.id IS 'API Key ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_api_keys.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_api_keys.user_id IS '归属用户';
COMMENT ON COLUMN sys_api_keys.key_hash IS 'Key 哈希，只存哈希';
COMMENT ON COLUMN sys_api_keys.scopes IS '授权范围 JSON';
COMMENT ON COLUMN sys_api_keys.expires_at IS '过期时间；为空表示不过期';
COMMENT ON COLUMN sys_api_keys.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_api_keys.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_audit_logs IS '审计日志；只追加不更新，删除工作区时 RESTRICT';
COMMENT ON COLUMN sys_audit_logs.id IS '审计记录 ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_audit_logs.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_audit_logs.actor IS '操作者；删除用户后可替换为不可逆散列';
COMMENT ON COLUMN sys_audit_logs.action IS '动作标识，点分命名，如 system.migrate';
COMMENT ON COLUMN sys_audit_logs.target IS '操作对象；无明确对象时为空';
COMMENT ON COLUMN sys_audit_logs.detail_json IS '结构化细节，禁止写入敏感信息';
COMMENT ON COLUMN sys_audit_logs.created_at IS '记录时间（UTC）';

COMMENT ON TABLE sys_idempotency_keys IS '幂等键；创建 run 与直调去重';
COMMENT ON COLUMN sys_idempotency_keys.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_idempotency_keys.scope IS '幂等作用域';
COMMENT ON COLUMN sys_idempotency_keys.key IS '幂等键';
COMMENT ON COLUMN sys_idempotency_keys.request_hash IS '请求哈希，用于识别重复请求';
COMMENT ON COLUMN sys_idempotency_keys.response_ref IS '首次响应引用';
COMMENT ON COLUMN sys_idempotency_keys.expires_at IS '过期时间';
COMMENT ON COLUMN sys_idempotency_keys.created_at IS '创建时间（UTC）';

COMMENT ON TABLE sys_platform_state IS '全局单行控制表；kill switch 与注册表版本';
COMMENT ON COLUMN sys_platform_state.id IS '固定为 1 的单行主键';
COMMENT ON COLUMN sys_platform_state.kill_switch IS '全局刹车开关';
COMMENT ON COLUMN sys_platform_state.registry_version IS '注册表版本，发布时递增';
COMMENT ON COLUMN sys_platform_state.updated_by IS '最近修改人';
COMMENT ON COLUMN sys_platform_state.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_quotas IS '配额；Redis 计数，PostgreSQL 兜底与对账';
COMMENT ON COLUMN sys_quotas.id IS '配额 ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_quotas.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_quotas.subject_type IS '配额主体类型：user / api_key / agent / workspace';
COMMENT ON COLUMN sys_quotas.subject_id IS '配额主体 ID';
COMMENT ON COLUMN sys_quotas.period IS '统计周期';
COMMENT ON COLUMN sys_quotas.limit_json IS '配额上限 JSON';
COMMENT ON COLUMN sys_quotas.used_json IS '已用量 JSON';
COMMENT ON COLUMN sys_quotas.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_quotas.updated_at IS '更新时间（UTC）';

COMMENT ON TABLE sys_usage_records IS '模型用量台账；日预算与报表的聚合源';
COMMENT ON COLUMN sys_usage_records.id IS '用量记录 ID（UUIDv7，应用生成）';
COMMENT ON COLUMN sys_usage_records.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_usage_records.run_id IS '所属 run；直调或 spike 通道为空';
COMMENT ON COLUMN sys_usage_records.actor_id IS '触发调用的用户；系统任务为空';
COMMENT ON COLUMN sys_usage_records.model IS '模型标识';
COMMENT ON COLUMN sys_usage_records.input_tokens IS '输入 Token 数';
COMMENT ON COLUMN sys_usage_records.output_tokens IS '输出 Token 数';
COMMENT ON COLUMN sys_usage_records.cost_usd IS '费用（美元）';
COMMENT ON COLUMN sys_usage_records.estimated IS '供应商未回传用量时为 true';
COMMENT ON COLUMN sys_usage_records.created_at IS '记录时间（UTC）';

COMMENT ON TABLE sys_tool_kv IS '脚本 KV；按 workspace + package 命名空间隔离';
COMMENT ON COLUMN sys_tool_kv.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_tool_kv.package_id IS '脚本包 ID，作为命名空间';
COMMENT ON COLUMN sys_tool_kv.key IS '键';
COMMENT ON COLUMN sys_tool_kv.value_json IS '值 JSON';
COMMENT ON COLUMN sys_tool_kv.updated_at IS '更新时间（UTC）';
