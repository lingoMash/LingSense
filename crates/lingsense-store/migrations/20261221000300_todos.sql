-- 站内待办：与站内通知、站内消息相互独立的业务对象，每个收件人一条独立记录、已读与完成状态。
-- 待办以 completed_at 是否为空区分未完成与已完成；完成即视为已读（read_at 为空时同时补写）。
-- 删除策略：发送者 / 创建人删除时置空保留待办；收件人删除时级联清理其待办，避免阻塞用户删除。

CREATE TABLE sys_todos (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    sender_id bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    recipient_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    title text NOT NULL,
    content text NOT NULL,
    level text NOT NULL DEFAULT 'info',
    read_at timestamptz,
    completed_at timestamptz,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_todos_pkey PRIMARY KEY (id),
    CONSTRAINT sys_todos_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT sys_todos_content_check CHECK (char_length(content) BETWEEN 1 AND 10000),
    CONSTRAINT sys_todos_level_check CHECK (level IN ('info', 'success', 'warning', 'error'))
);

COMMENT ON TABLE sys_todos IS '站内待办：每个收件人一条记录与独立已读、完成状态';
COMMENT ON COLUMN sys_todos.id IS '雪花 ID';
COMMENT ON COLUMN sys_todos.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_todos.sender_id IS '发送者用户 ID；系统路径可为空，用户删除后置空';
COMMENT ON COLUMN sys_todos.recipient_id IS '收件人用户 ID；每位收件人独立一条待办';
COMMENT ON COLUMN sys_todos.title IS '标题；去除首尾空白后 1–200 字符';
COMMENT ON COLUMN sys_todos.content IS '正文；去除首尾空白后 1–10000 字符';
COMMENT ON COLUMN sys_todos.level IS '级别：info / success / warning / error';
COMMENT ON COLUMN sys_todos.read_at IS '已读时间（UTC）；未读为空，完成时补写';
COMMENT ON COLUMN sys_todos.completed_at IS '完成时间（UTC）；为空表示未完成';
COMMENT ON COLUMN sys_todos.created_by IS '创建人用户 ID；随发送者写入，用户删除后置空';
COMMENT ON COLUMN sys_todos.created_at IS '创建时间（UTC）';

-- 收件人分页倒序查询：工作区 + 收件人 + 创建时间倒序，同时间按 ID 倒序稳定排序。
CREATE INDEX sys_todos_recipient_created_idx
    ON sys_todos (workspace_id, recipient_id, created_at DESC, id DESC);

-- 未完成数统计与未完成筛选：只覆盖未完成记录的部分索引。
CREATE INDEX sys_todos_recipient_open_idx
    ON sys_todos (workspace_id, recipient_id)
    WHERE completed_at IS NULL;
