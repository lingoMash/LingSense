-- 知识库受控词表：标准词 + 别名，供分词引擎在入库与检索分词时引用。
-- 菜单 / 按钮固定 ID 续取 4194212（知识库按钮已用至 4194211）。

-- 1. 受控词条：标准词与说明。
CREATE TABLE kb_vocabulary_entries (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    term text NOT NULL,
    description text NOT NULL DEFAULT '',
    version bigint NOT NULL DEFAULT 1,
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_vocabulary_entries_pkey PRIMARY KEY (id),
    CONSTRAINT kb_vocabulary_entries_term_check CHECK (
        char_length(term) BETWEEN 1 AND 80
        AND btrim(term) <> ''
        AND term !~ '[[:cntrl:]]'
    ),
    CONSTRAINT kb_vocabulary_entries_description_check CHECK (char_length(description) <= 500)
);

COMMENT ON TABLE kb_vocabulary_entries IS '知识库受控词表：标准词与说明，分词时作为完整词元并作为别名归一目标';
COMMENT ON COLUMN kb_vocabulary_entries.id IS '雪花 ID';
COMMENT ON COLUMN kb_vocabulary_entries.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_vocabulary_entries.term IS '标准词；工作区内不区分大小写唯一，且不得与其他词条的别名重复';
COMMENT ON COLUMN kb_vocabulary_entries.description IS '说明；可为空';
COMMENT ON COLUMN kb_vocabulary_entries.version IS '乐观锁版本';
COMMENT ON COLUMN kb_vocabulary_entries.created_dept_id IS '创建部门；部门删除后置空';
COMMENT ON COLUMN kb_vocabulary_entries.created_by IS '创建者；用户删除后置空';
COMMENT ON COLUMN kb_vocabulary_entries.updated_by IS '更新者；用户删除后置空';
COMMENT ON COLUMN kb_vocabulary_entries.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN kb_vocabulary_entries.updated_at IS '更新时间（UTC）';

CREATE UNIQUE INDEX kb_vocabulary_entries_term_key
    ON kb_vocabulary_entries (workspace_id, lower(term));
CREATE INDEX kb_vocabulary_entries_created_idx
    ON kb_vocabulary_entries (workspace_id, created_at DESC, id DESC);

-- 2. 受控词别名：非标准词，分词时归一为标准词。
CREATE TABLE kb_vocabulary_aliases (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    entry_id bigint NOT NULL REFERENCES kb_vocabulary_entries (id) ON DELETE CASCADE,
    alias text NOT NULL,
    ordinal integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_vocabulary_aliases_pkey PRIMARY KEY (id),
    CONSTRAINT kb_vocabulary_aliases_alias_check CHECK (
        char_length(alias) BETWEEN 1 AND 80
        AND btrim(alias) <> ''
        AND alias !~ '[[:cntrl:]]'
    ),
    CONSTRAINT kb_vocabulary_aliases_ordinal_check CHECK (ordinal >= 0)
);

COMMENT ON TABLE kb_vocabulary_aliases IS '知识库受控词别名：非标准词，分词时归一为所属标准词';
COMMENT ON COLUMN kb_vocabulary_aliases.id IS '雪花 ID';
COMMENT ON COLUMN kb_vocabulary_aliases.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_vocabulary_aliases.entry_id IS '所属词条；词条删除后级联删除';
COMMENT ON COLUMN kb_vocabulary_aliases.alias IS '别名；工作区内不区分大小写唯一，且不得与任何标准词重复';
COMMENT ON COLUMN kb_vocabulary_aliases.ordinal IS '别名顺序；用于稳定展示';
COMMENT ON COLUMN kb_vocabulary_aliases.created_at IS '创建时间（UTC）';

CREATE UNIQUE INDEX kb_vocabulary_aliases_alias_key
    ON kb_vocabulary_aliases (workspace_id, lower(alias));
CREATE INDEX kb_vocabulary_aliases_entry_idx
    ON kb_vocabulary_aliases (workspace_id, entry_id, ordinal);

-- 3. 受控词表管理按钮。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194212, 4190209, 4194201, 'button', '管理受控词表', 'Manage Controlled Vocabulary', NULL, NULL,
     'kb_vocabulary_update', NULL, 11, true, 'active', false, true);

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194212);
