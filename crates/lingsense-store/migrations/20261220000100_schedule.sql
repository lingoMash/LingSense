-- 定时任务：调度定义、触发台账、运行台账与调度器租约。
-- 正确性由 PostgreSQL 唯一约束与行锁保证；租约只做降载与观测。

-- 1. 调度定义。
CREATE TABLE sys_schedules (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    status text NOT NULL DEFAULT 'draft',
    origin text NOT NULL DEFAULT 'manual',
    trigger_kind text NOT NULL,
    cron_expr text,
    timezone text NOT NULL DEFAULT 'UTC',
    run_at timestamptz,
    target_kind text NOT NULL,
    target_id text NOT NULL,
    target_entry text,
    target_args jsonb NOT NULL DEFAULT '{}'::jsonb,
    max_parallel smallint NOT NULL DEFAULT 1,
    overflow_policy text NOT NULL DEFAULT 'skip',
    misfire_policy text NOT NULL DEFAULT 'skip',
    timeout_seconds integer,
    next_fire_at timestamptz,
    last_fired_at timestamptz,
    last_run_status text,
    version bigint NOT NULL DEFAULT 1,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_schedules_pkey PRIMARY KEY (id),
    CONSTRAINT sys_schedules_name_len_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT sys_schedules_status_check CHECK (
        status IN ('draft', 'active', 'paused', 'completed', 'archived')
    ),
    CONSTRAINT sys_schedules_origin_check CHECK (origin IN ('manual', 'proposal')),
    CONSTRAINT sys_schedules_trigger_kind_check CHECK (trigger_kind IN ('cron', 'once')),
    CONSTRAINT sys_schedules_trigger_shape_check CHECK (
        (trigger_kind = 'cron' AND cron_expr IS NOT NULL AND run_at IS NULL)
        OR (trigger_kind = 'once' AND run_at IS NOT NULL AND cron_expr IS NULL)
    ),
    CONSTRAINT sys_schedules_cron_expr_check CHECK (
        cron_expr IS NULL OR char_length(cron_expr) BETWEEN 1 AND 200
    ),
    CONSTRAINT sys_schedules_timezone_check CHECK (char_length(timezone) BETWEEN 1 AND 64),
    CONSTRAINT sys_schedules_target_kind_check CHECK (target_kind IN ('script', 'builtin', 'run')),
    CONSTRAINT sys_schedules_target_id_check CHECK (char_length(target_id) BETWEEN 1 AND 128),
    CONSTRAINT sys_schedules_target_entry_check CHECK (
        target_entry IS NULL OR char_length(target_entry) BETWEEN 1 AND 120
    ),
    CONSTRAINT sys_schedules_target_args_check CHECK (jsonb_typeof(target_args) = 'object'),
    CONSTRAINT sys_schedules_max_parallel_check CHECK (max_parallel >= 1),
    CONSTRAINT sys_schedules_overflow_policy_check CHECK (overflow_policy IN ('skip', 'queue')),
    CONSTRAINT sys_schedules_misfire_policy_check CHECK (misfire_policy IN ('skip', 'fire_once')),
    CONSTRAINT sys_schedules_timeout_check CHECK (timeout_seconds IS NULL OR timeout_seconds > 0)
);

COMMENT ON TABLE sys_schedules IS '定时任务定义；cron / 一次性触发、执行目标、并发与错过策略及下一次触发时间';
COMMENT ON COLUMN sys_schedules.id IS '雪花 ID';
COMMENT ON COLUMN sys_schedules.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_schedules.name IS '任务名称';
COMMENT ON COLUMN sys_schedules.description IS '任务说明';
COMMENT ON COLUMN sys_schedules.status IS '状态：draft 草稿 / active 启用 / paused 暂停 / completed 已完成 / archived 已归档';
COMMENT ON COLUMN sys_schedules.origin IS '来源：manual 人工创建 / proposal 提案（预留）';
COMMENT ON COLUMN sys_schedules.trigger_kind IS '触发方式：cron 定时 / once 一次性';
COMMENT ON COLUMN sys_schedules.cron_expr IS '6 段秒级 cron 表达式；仅 cron 触发有值';
COMMENT ON COLUMN sys_schedules.timezone IS 'cron 解释使用的 IANA 时区名';
COMMENT ON COLUMN sys_schedules.run_at IS '一次性执行时间（UTC）；仅 once 触发有值';
COMMENT ON COLUMN sys_schedules.target_kind IS '目标类型：script 脚本入口 / builtin 内置任务 / run Agent 运行（预留）';
COMMENT ON COLUMN sys_schedules.target_id IS '目标标识：脚本 ID 或内置任务 ID';
COMMENT ON COLUMN sys_schedules.target_entry IS '脚本入口名；仅 script 目标使用';
COMMENT ON COLUMN sys_schedules.target_args IS '目标参数（JSON 对象）';
COMMENT ON COLUMN sys_schedules.max_parallel IS '全局在途运行上限；1 表示跨实例全局单例';
COMMENT ON COLUMN sys_schedules.overflow_policy IS '重叠策略：skip 跳过并记账 / queue 排队（预留）';
COMMENT ON COLUMN sys_schedules.misfire_policy IS '错过策略：skip 跳过 / fire_once 对最近一次到期槽补跑一次';
COMMENT ON COLUMN sys_schedules.timeout_seconds IS '任务级超时秒数；为空使用目标默认值';
COMMENT ON COLUMN sys_schedules.next_fire_at IS '下一次计划触发时间（UTC）；非 active 状态为空';
COMMENT ON COLUMN sys_schedules.last_fired_at IS '最近一次触发处理时间（UTC）';
COMMENT ON COLUMN sys_schedules.last_run_status IS '最近一次运行状态';
COMMENT ON COLUMN sys_schedules.version IS '乐观锁版本';
COMMENT ON COLUMN sys_schedules.created_by IS '创建者用户 ID（同时作为运行执行身份所有者）';
COMMENT ON COLUMN sys_schedules.updated_by IS '最后更新人用户 ID';
COMMENT ON COLUMN sys_schedules.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_schedules.updated_at IS '更新时间（UTC）';

-- 2. 触发台账。
CREATE TABLE sys_schedule_fires (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    schedule_id bigint NOT NULL REFERENCES sys_schedules (id) ON DELETE CASCADE,
    trigger_source text NOT NULL,
    slot_at timestamptz,
    outcome text NOT NULL,
    reason text,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_schedule_fires_pkey PRIMARY KEY (id),
    CONSTRAINT sys_schedule_fires_trigger_source_check CHECK (
        trigger_source IN ('schedule', 'manual')
    ),
    CONSTRAINT sys_schedule_fires_outcome_check CHECK (
        outcome IN ('run_created', 'skipped_overflow', 'skipped_misfire', 'rejected')
    ),
    CONSTRAINT sys_schedule_fires_slot_check CHECK (
        (trigger_source = 'schedule' AND slot_at IS NOT NULL)
        OR (trigger_source = 'manual' AND slot_at IS NULL)
    )
);

COMMENT ON TABLE sys_schedule_fires IS '触发台账：一次到期或手动触发的处理事实；计划触发槽位唯一';
COMMENT ON COLUMN sys_schedule_fires.id IS '雪花 ID';
COMMENT ON COLUMN sys_schedule_fires.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_schedule_fires.schedule_id IS '所属任务';
COMMENT ON COLUMN sys_schedule_fires.trigger_source IS '触发来源：schedule 计划触发 / manual 手动触发';
COMMENT ON COLUMN sys_schedule_fires.slot_at IS '计划触发槽位（UTC）；手动触发为空';
COMMENT ON COLUMN sys_schedule_fires.outcome IS '处理结果：run_created / skipped_overflow / skipped_misfire / rejected';
COMMENT ON COLUMN sys_schedule_fires.reason IS '跳过或拒绝原因码';
COMMENT ON COLUMN sys_schedule_fires.created_at IS '记录时间（UTC）';

-- 3. 运行台账。
CREATE TABLE sys_schedule_runs (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    schedule_id bigint NOT NULL REFERENCES sys_schedules (id) ON DELETE CASCADE,
    fire_id bigint NOT NULL REFERENCES sys_schedule_fires (id) ON DELETE CASCADE,
    trigger_source text NOT NULL,
    status text NOT NULL DEFAULT 'queued',
    snapshot jsonb NOT NULL,
    runner_id text,
    attempt smallint NOT NULL DEFAULT 1,
    dispatched_at timestamptz,
    claimed_at timestamptz,
    started_at timestamptz,
    finished_at timestamptz,
    lease_expires_at timestamptz,
    error_code text,
    error_message text,
    result jsonb,
    logs text,
    duration_ms bigint,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_schedule_runs_pkey PRIMARY KEY (id),
    CONSTRAINT sys_schedule_runs_fire_key UNIQUE (fire_id),
    CONSTRAINT sys_schedule_runs_trigger_source_check CHECK (
        trigger_source IN ('schedule', 'manual')
    ),
    CONSTRAINT sys_schedule_runs_status_check CHECK (
        status IN ('queued', 'running', 'succeeded', 'failed', 'timed_out', 'canceled')
    ),
    CONSTRAINT sys_schedule_runs_snapshot_check CHECK (jsonb_typeof(snapshot) = 'object'),
    CONSTRAINT sys_schedule_runs_attempt_check CHECK (attempt >= 1),
    CONSTRAINT sys_schedule_runs_duration_check CHECK (duration_ms IS NULL OR duration_ms >= 0)
);

COMMENT ON TABLE sys_schedule_runs IS '运行台账：一次触发对应的执行记录、目标快照、租约与结果';
COMMENT ON COLUMN sys_schedule_runs.id IS '雪花 ID；同时作为 NATS Nats-Msg-Id 去重键';
COMMENT ON COLUMN sys_schedule_runs.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_schedule_runs.schedule_id IS '所属任务';
COMMENT ON COLUMN sys_schedule_runs.fire_id IS '对应触发台账；一个触发至多一个运行';
COMMENT ON COLUMN sys_schedule_runs.trigger_source IS '触发来源：schedule 计划触发 / manual 手动触发';
COMMENT ON COLUMN sys_schedule_runs.status IS '状态：queued / running / succeeded / failed / timed_out / canceled';
COMMENT ON COLUMN sys_schedule_runs.snapshot IS '触发瞬间固化的目标、参数与所有者快照（JSON 对象）';
COMMENT ON COLUMN sys_schedule_runs.runner_id IS '认领并执行该运行的实例标识';
COMMENT ON COLUMN sys_schedule_runs.attempt IS '执行尝试序号';
COMMENT ON COLUMN sys_schedule_runs.dispatched_at IS '最近一次派发到队列的时间（outbox 标记）';
COMMENT ON COLUMN sys_schedule_runs.claimed_at IS 'worker 认领时间';
COMMENT ON COLUMN sys_schedule_runs.started_at IS '开始执行时间';
COMMENT ON COLUMN sys_schedule_runs.finished_at IS '结束时间';
COMMENT ON COLUMN sys_schedule_runs.lease_expires_at IS '执行租约到期时间；心跳续期，终态清空';
COMMENT ON COLUMN sys_schedule_runs.error_code IS '失败或超时的稳定错误码';
COMMENT ON COLUMN sys_schedule_runs.error_message IS '失败说明';
COMMENT ON COLUMN sys_schedule_runs.result IS '执行结果（JSON）';
COMMENT ON COLUMN sys_schedule_runs.logs IS '执行日志（调用方按上限截断）';
COMMENT ON COLUMN sys_schedule_runs.duration_ms IS '执行耗时（毫秒）';
COMMENT ON COLUMN sys_schedule_runs.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN sys_schedule_runs.updated_at IS '更新时间（UTC）';

-- 4. 调度器租约（部署全局单行，不按工作区隔离）。
CREATE TABLE sys_scheduler_leases (
    name text NOT NULL,
    holder_id text NOT NULL,
    acquired_at timestamptz NOT NULL,
    renewed_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT sys_scheduler_leases_pkey PRIMARY KEY (name),
    CONSTRAINT sys_scheduler_leases_expiry_check CHECK (expires_at > renewed_at)
);

COMMENT ON TABLE sys_scheduler_leases IS '调度器租约；部署全局单行，仅用于降载与 leader 观测';
COMMENT ON COLUMN sys_scheduler_leases.name IS '租约名，如 scheduler';
COMMENT ON COLUMN sys_scheduler_leases.holder_id IS '当前持有者实例标识';
COMMENT ON COLUMN sys_scheduler_leases.acquired_at IS '本次持有开始时间（UTC）';
COMMENT ON COLUMN sys_scheduler_leases.renewed_at IS '最近一次续期时间（UTC）';
COMMENT ON COLUMN sys_scheduler_leases.expires_at IS '租约到期时间（UTC）';

-- 5. 索引。
CREATE INDEX sys_schedules_due_idx
    ON sys_schedules (workspace_id, next_fire_at) WHERE status = 'active';
CREATE INDEX sys_schedules_status_idx
    ON sys_schedules (workspace_id, status);

CREATE UNIQUE INDEX sys_schedule_fires_slot_key
    ON sys_schedule_fires (schedule_id, slot_at) WHERE trigger_source = 'schedule';
CREATE INDEX sys_schedule_fires_schedule_created_idx
    ON sys_schedule_fires (schedule_id, created_at DESC);
CREATE INDEX sys_schedule_fires_workspace_created_idx
    ON sys_schedule_fires (workspace_id, created_at);

CREATE INDEX sys_schedule_runs_schedule_created_idx
    ON sys_schedule_runs (schedule_id, created_at DESC, id DESC);
CREATE INDEX sys_schedule_runs_queued_idx
    ON sys_schedule_runs (workspace_id, created_at) WHERE status = 'queued';
CREATE INDEX sys_schedule_runs_running_lease_idx
    ON sys_schedule_runs (lease_expires_at) WHERE status = 'running';
