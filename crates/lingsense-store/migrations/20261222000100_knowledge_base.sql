-- 知识库：知识库、分类、文档、切片、全局模型设置与菜单 / 权限种子。
-- 菜单 / 按钮固定 ID 续取 4194201–4194211（消息发送已用至 4194200）。

-- 1. 知识库：归属部门 + 库级可读范围。
CREATE TABLE kb_bases (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    owner_dept_id bigint NOT NULL REFERENCES sys_departments (id) ON DELETE RESTRICT,
    read_scope text NOT NULL DEFAULT 'dept',
    object_prefix text NOT NULL,
    version bigint NOT NULL DEFAULT 1,
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_bases_pkey PRIMARY KEY (id),
    CONSTRAINT kb_bases_name_check CHECK (
        char_length(name) BETWEEN 1 AND 80
        AND name !~ '[[:cntrl:]]'
        AND position('/' in name) = 0
        AND position(chr(92) in name) = 0
        AND name NOT IN ('.', '..')
    ),
    CONSTRAINT kb_bases_description_check CHECK (char_length(description) <= 500),
    CONSTRAINT kb_bases_read_scope_check CHECK (
        read_scope IN ('all', 'dept_and_children', 'dept')
    ),
    CONSTRAINT kb_bases_object_prefix_check CHECK (
        char_length(object_prefix) BETWEEN 1 AND 512
    )
);

COMMENT ON TABLE kb_bases IS '知识库：归属部门、库级可读范围与对象存储根前缀';
COMMENT ON COLUMN kb_bases.id IS '雪花 ID';
COMMENT ON COLUMN kb_bases.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_bases.name IS '知识库名称；工作区内不区分大小写唯一';
COMMENT ON COLUMN kb_bases.description IS '描述；可为空';
COMMENT ON COLUMN kb_bases.owner_dept_id IS '归属部门：可读范围锚点与管理边界依据';
COMMENT ON COLUMN kb_bases.read_scope IS '可读范围：all 全部 / dept_and_children 部门及以下 / dept 本部门';
COMMENT ON COLUMN kb_bases.object_prefix IS '对象存储根前缀：knowledge/{workspace_id}/{name}/';
COMMENT ON COLUMN kb_bases.version IS '乐观锁版本';
COMMENT ON COLUMN kb_bases.created_dept_id IS '创建部门；部门删除后置空';
COMMENT ON COLUMN kb_bases.created_by IS '创建者；用户删除后置空';
COMMENT ON COLUMN kb_bases.updated_by IS '更新者；用户删除后置空';
COMMENT ON COLUMN kb_bases.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN kb_bases.updated_at IS '更新时间（UTC）';

CREATE UNIQUE INDEX kb_bases_name_key
    ON kb_bases (workspace_id, lower(name));
CREATE INDEX kb_bases_owner_dept_idx
    ON kb_bases (workspace_id, owner_dept_id);

-- 2. 知识库分类：库内多级目录树；与对象存储目录前缀一一对应。
CREATE TABLE kb_categories (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    knowledge_base_id bigint NOT NULL REFERENCES kb_bases (id) ON DELETE CASCADE,
    parent_id bigint REFERENCES kb_categories (id) ON DELETE RESTRICT,
    ancestors text NOT NULL DEFAULT '',
    name text NOT NULL,
    object_prefix text NOT NULL,
    version bigint NOT NULL DEFAULT 1,
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_categories_pkey PRIMARY KEY (id),
    CONSTRAINT kb_categories_parent_not_self_check CHECK (
        parent_id IS NULL OR parent_id <> id
    ),
    CONSTRAINT kb_categories_name_check CHECK (
        char_length(name) BETWEEN 1 AND 80
        AND name !~ '[[:cntrl:]]'
        AND position('/' in name) = 0
        AND position(chr(92) in name) = 0
        AND name NOT IN ('.', '..')
    ),
    CONSTRAINT kb_categories_object_prefix_check CHECK (
        char_length(object_prefix) BETWEEN 1 AND 512
    )
);

COMMENT ON TABLE kb_categories IS '知识库分类树：库内多级目录，与对象存储目录前缀一一对应';
COMMENT ON COLUMN kb_categories.id IS '雪花 ID';
COMMENT ON COLUMN kb_categories.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_categories.knowledge_base_id IS '所属知识库';
COMMENT ON COLUMN kb_categories.parent_id IS '上级分类；为空表示知识库根目录';
COMMENT ON COLUMN kb_categories.ancestors IS '祖先分类 ID 路径，逗号分隔';
COMMENT ON COLUMN kb_categories.name IS '分类名称；同知识库同级不区分大小写唯一';
COMMENT ON COLUMN kb_categories.object_prefix IS '对象存储目录前缀；以 / 结尾';
COMMENT ON COLUMN kb_categories.version IS '乐观锁版本';
COMMENT ON COLUMN kb_categories.created_dept_id IS '创建部门；部门删除后置空';
COMMENT ON COLUMN kb_categories.created_by IS '创建者；用户删除后置空';
COMMENT ON COLUMN kb_categories.updated_by IS '更新者；用户删除后置空';
COMMENT ON COLUMN kb_categories.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN kb_categories.updated_at IS '更新时间（UTC）';

CREATE UNIQUE INDEX kb_categories_sibling_name_key
    ON kb_categories (workspace_id, knowledge_base_id, coalesce(parent_id, 0), lower(name));
CREATE INDEX kb_categories_kb_idx
    ON kb_categories (workspace_id, knowledge_base_id, parent_id);
CREATE INDEX kb_categories_parent_idx
    ON kb_categories (workspace_id, parent_id);

-- 3. 知识库文档：原始对象归档与解析索引状态。
CREATE TABLE kb_documents (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    knowledge_base_id bigint NOT NULL REFERENCES kb_bases (id) ON DELETE CASCADE,
    category_id bigint NOT NULL REFERENCES kb_categories (id) ON DELETE CASCADE,
    original_name text NOT NULL,
    content_type text,
    size_bytes bigint NOT NULL,
    hash text NOT NULL,
    object_key text NOT NULL,
    index_status text NOT NULL DEFAULT 'pending',
    index_error text,
    index_attempts integer NOT NULL DEFAULT 0,
    index_started_at timestamptz,
    index_finished_at timestamptz,
    char_count integer NOT NULL DEFAULT 0,
    chunk_count integer NOT NULL DEFAULT 0,
    version bigint NOT NULL DEFAULT 1,
    created_dept_id bigint REFERENCES sys_departments (id) ON DELETE SET NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_documents_pkey PRIMARY KEY (id),
    CONSTRAINT kb_documents_hash_check CHECK (hash ~ '^[0-9a-f]{64}$'),
    CONSTRAINT kb_documents_size_check CHECK (size_bytes > 0),
    CONSTRAINT kb_documents_name_check CHECK (
        char_length(original_name) BETWEEN 1 AND 255
        AND original_name !~ '[[:cntrl:]]'
        AND position('/' in original_name) = 0
        AND position(chr(92) in original_name) = 0
    ),
    CONSTRAINT kb_documents_status_check CHECK (
        index_status IN ('pending', 'running', 'indexed', 'failed')
    ),
    CONSTRAINT kb_documents_attempts_check CHECK (index_attempts >= 0),
    CONSTRAINT kb_documents_counts_check CHECK (char_count >= 0 AND chunk_count >= 0)
);

COMMENT ON TABLE kb_documents IS '知识库文档：分类目录下的原始对象与解析索引状态';
COMMENT ON COLUMN kb_documents.id IS '雪花 ID';
COMMENT ON COLUMN kb_documents.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_documents.knowledge_base_id IS '所属知识库';
COMMENT ON COLUMN kb_documents.category_id IS '所属分类';
COMMENT ON COLUMN kb_documents.original_name IS '原始文件名；同分类不区分大小写唯一';
COMMENT ON COLUMN kb_documents.content_type IS '推断的 MIME 类型';
COMMENT ON COLUMN kb_documents.size_bytes IS '原始字节数';
COMMENT ON COLUMN kb_documents.hash IS '内容 SHA-256，小写十六进制';
COMMENT ON COLUMN kb_documents.object_key IS '对象存储键：所属分类前缀 + 原始文件名';
COMMENT ON COLUMN kb_documents.index_status IS '索引状态：pending / running / indexed / failed';
COMMENT ON COLUMN kb_documents.index_error IS '最近一次索引失败摘要（脱敏截断）';
COMMENT ON COLUMN kb_documents.index_attempts IS '索引尝试次数';
COMMENT ON COLUMN kb_documents.index_started_at IS '本次索引开始时间（UTC）';
COMMENT ON COLUMN kb_documents.index_finished_at IS '最近一次索引结束时间（UTC）';
COMMENT ON COLUMN kb_documents.char_count IS '解析文本字符数';
COMMENT ON COLUMN kb_documents.chunk_count IS '切片数量';
COMMENT ON COLUMN kb_documents.version IS '乐观锁版本';
COMMENT ON COLUMN kb_documents.created_dept_id IS '创建部门；部门删除后置空';
COMMENT ON COLUMN kb_documents.created_by IS '上传者；用户删除后置空';
COMMENT ON COLUMN kb_documents.updated_by IS '更新者；用户删除后置空';
COMMENT ON COLUMN kb_documents.created_at IS '创建时间（UTC）';
COMMENT ON COLUMN kb_documents.updated_at IS '更新时间（UTC）';

CREATE UNIQUE INDEX kb_documents_category_name_key
    ON kb_documents (workspace_id, category_id, lower(original_name));
CREATE INDEX kb_documents_kb_idx
    ON kb_documents (workspace_id, knowledge_base_id, created_at DESC);
CREATE INDEX kb_documents_category_idx
    ON kb_documents (workspace_id, category_id);
CREATE INDEX kb_documents_status_idx
    ON kb_documents (workspace_id, index_status, created_at);

-- 4. 知识库切片：向量与全文索引的命中单位。
CREATE TABLE kb_chunks (
    id bigint NOT NULL,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    knowledge_base_id bigint NOT NULL REFERENCES kb_bases (id) ON DELETE CASCADE,
    category_id bigint NOT NULL REFERENCES kb_categories (id) ON DELETE CASCADE,
    document_id bigint NOT NULL REFERENCES kb_documents (id) ON DELETE CASCADE,
    ordinal integer NOT NULL,
    content text NOT NULL,
    char_count integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_chunks_pkey PRIMARY KEY (id),
    CONSTRAINT kb_chunks_document_ordinal_key UNIQUE (document_id, ordinal),
    CONSTRAINT kb_chunks_ordinal_check CHECK (ordinal >= 0),
    CONSTRAINT kb_chunks_char_count_check CHECK (char_count > 0)
);

COMMENT ON TABLE kb_chunks IS '知识库切片：解析文本切分单元，供向量与全文检索命中';
COMMENT ON COLUMN kb_chunks.id IS '雪花 ID';
COMMENT ON COLUMN kb_chunks.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_chunks.knowledge_base_id IS '所属知识库';
COMMENT ON COLUMN kb_chunks.category_id IS '所属分类';
COMMENT ON COLUMN kb_chunks.document_id IS '所属文档';
COMMENT ON COLUMN kb_chunks.ordinal IS '文档内切片序号；从 0 开始';
COMMENT ON COLUMN kb_chunks.content IS '切片文本';
COMMENT ON COLUMN kb_chunks.char_count IS '切片字符数';
COMMENT ON COLUMN kb_chunks.created_at IS '创建时间（UTC）';

CREATE INDEX kb_chunks_document_idx
    ON kb_chunks (workspace_id, document_id, ordinal);

-- 5. 全局知识库模型设置：单工作区一行。
CREATE TABLE kb_settings (
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    chat_model_id bigint REFERENCES sys_models (id) ON DELETE SET NULL,
    embedding_model_id bigint REFERENCES sys_models (id) ON DELETE SET NULL,
    version bigint NOT NULL DEFAULT 1,
    updated_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT kb_settings_pkey PRIMARY KEY (workspace_id)
);

COMMENT ON TABLE kb_settings IS '全局知识库模型设置：对话模型（图片理解 / 关系抽取）与嵌入模型';
COMMENT ON COLUMN kb_settings.workspace_id IS '所属工作区';
COMMENT ON COLUMN kb_settings.chat_model_id IS '对话模型；模型删除后置空';
COMMENT ON COLUMN kb_settings.embedding_model_id IS '嵌入模型；模型删除后置空';
COMMENT ON COLUMN kb_settings.version IS '乐观锁版本；未配置时接口输出 0';
COMMENT ON COLUMN kb_settings.updated_by IS '更新者；用户删除后置空';
COMMENT ON COLUMN kb_settings.updated_at IS '更新时间（UTC）';

-- 6. 一级页面菜单「知识库」与按钮权限种子。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194201, 4190209, NULL, 'page', '知识库', 'Knowledge',
     '/knowledge', '/knowledge/index.vue', 'kb_read',
     'icon-park-outline:book-open', 16, true, 'active', false, true),
    (4194202, 4190209, 4194201, 'button', '创建知识库', 'Create Knowledge Base', NULL, NULL,
     'kb_create', NULL, 1, true, 'active', false, true),
    (4194203, 4190209, 4194201, 'button', '编辑知识库', 'Update Knowledge Base', NULL, NULL,
     'kb_update', NULL, 2, true, 'active', false, true),
    (4194204, 4190209, 4194201, 'button', '删除知识库', 'Delete Knowledge Base', NULL, NULL,
     'kb_delete', NULL, 3, true, 'active', false, true),
    (4194205, 4190209, 4194201, 'button', '创建分类', 'Create Category', NULL, NULL,
     'kb_category_create', NULL, 4, true, 'active', false, true),
    (4194206, 4190209, 4194201, 'button', '编辑分类', 'Update Category', NULL, NULL,
     'kb_category_update', NULL, 5, true, 'active', false, true),
    (4194207, 4190209, 4194201, 'button', '删除分类', 'Delete Category', NULL, NULL,
     'kb_category_delete', NULL, 6, true, 'active', false, true),
    (4194208, 4190209, 4194201, 'button', '上传文档', 'Upload Document', NULL, NULL,
     'kb_document_upload', NULL, 7, true, 'active', false, true),
    (4194209, 4190209, 4194201, 'button', '删除文档', 'Delete Document', NULL, NULL,
     'kb_document_delete', NULL, 8, true, 'active', false, true),
    (4194210, 4190209, 4194201, 'button', '重新索引', 'Reparse Document', NULL, NULL,
     'kb_document_reparse', NULL, 9, true, 'active', false, true),
    (4194211, 4190209, 4194201, 'button', '知识库模型设置', 'Knowledge Model Settings', NULL, NULL,
     'kb_settings_update', NULL, 10, true, 'active', false, true);

-- 7. 内置角色授权：admin 全量；operator 默认只读（页面 + 读取工具码）。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id) VALUES
    (4190209, 4192001, 4194201),
    (4190209, 4192001, 4194202),
    (4190209, 4192001, 4194203),
    (4190209, 4192001, 4194204),
    (4190209, 4192001, 4194205),
    (4190209, 4192001, 4194206),
    (4190209, 4192001, 4194207),
    (4190209, 4192001, 4194208),
    (4190209, 4192001, 4194209),
    (4190209, 4192001, 4194210),
    (4190209, 4192001, 4194211),
    (4190209, 4192002, 4194201);

INSERT INTO sys_role_tools (workspace_id, role_id, tool_code) VALUES
    (4190209, 4192002, 'kb_read');
