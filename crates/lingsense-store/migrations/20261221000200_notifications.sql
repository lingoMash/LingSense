-- 站内通知：与站内消息相互独立的业务对象，每个收件人一条独立记录与已读状态。
-- 删除策略：发送者 / 创建人删除时置空保留通知；收件人删除时级联清理其通知，避免阻塞用户删除。

CREATE TABLE sys_notifications (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    sender_id bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    recipient_id bigint NOT NULL REFERENCES sys_users (id) ON DELETE CASCADE,
    title text NOT NULL,
    content text NOT NULL,
    level text NOT NULL DEFAULT 'info',
    read_at timestamptz,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_notifications_pkey PRIMARY KEY (id),
    CONSTRAINT sys_notifications_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT sys_notifications_content_check CHECK (char_length(content) BETWEEN 1 AND 10000),
    CONSTRAINT sys_notifications_level_check CHECK (level IN ('info', 'success', 'warning', 'error'))
);

COMMENT ON TABLE sys_notifications IS '站内通知：每个收件人一条记录与独立已读状态';
COMMENT ON COLUMN sys_notifications.id IS '雪花 ID';
COMMENT ON COLUMN sys_notifications.workspace_id IS '所属工作区';
COMMENT ON COLUMN sys_notifications.sender_id IS '发送者用户 ID；系统路径可为空，用户删除后置空';
COMMENT ON COLUMN sys_notifications.recipient_id IS '收件人用户 ID；每位收件人独立一条通知';
COMMENT ON COLUMN sys_notifications.title IS '标题；去除首尾空白后 1–200 字符';
COMMENT ON COLUMN sys_notifications.content IS '正文；去除首尾空白后 1–10000 字符';
COMMENT ON COLUMN sys_notifications.level IS '级别：info / success / warning / error';
COMMENT ON COLUMN sys_notifications.read_at IS '已读时间（UTC）；未读为空';
COMMENT ON COLUMN sys_notifications.created_by IS '创建人用户 ID；随发送者写入，用户删除后置空';
COMMENT ON COLUMN sys_notifications.created_at IS '创建时间（UTC）';

-- 收件人分页倒序查询：工作区 + 收件人 + 创建时间倒序，同时间按 ID 倒序稳定排序。
CREATE INDEX sys_notifications_recipient_created_idx
    ON sys_notifications (workspace_id, recipient_id, created_at DESC, id DESC);

-- 未读数与全部标记已读：只覆盖未读记录的部分索引。
CREATE INDEX sys_notifications_recipient_unread_idx
    ON sys_notifications (workspace_id, recipient_id)
    WHERE read_at IS NULL;
