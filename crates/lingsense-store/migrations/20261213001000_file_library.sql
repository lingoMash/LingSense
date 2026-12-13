-- 文件库：目录树、文件元数据与内容寻址去重。
--
-- 约定：
-- - 内容按 SHA-256 去重：同一工作区同 hash 只保留一条文件记录；
-- - 对象键由应用侧生成，形如 files/{workspace_id}/{hash 前两位}/{hash}；
-- - 目录与文件均保留 created_by，便于展示上传者与后续数据范围扩展。

-- 1. 目录：树形，同级目录名不区分大小写唯一。
CREATE TABLE sys_file_folders (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    parent_id bigint REFERENCES sys_file_folders (id) ON DELETE RESTRICT,
    name text NOT NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_file_folders_name_len_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT sys_file_folders_name_ctrl_check CHECK (name !~ '[[:cntrl:]]'),
    CONSTRAINT sys_file_folders_parent_not_self_check CHECK (parent_id IS NULL OR parent_id <> id)
);
CREATE UNIQUE INDEX sys_file_folders_sibling_name_key
    ON sys_file_folders (workspace_id, coalesce(parent_id, 0), lower(name));
CREATE INDEX sys_file_folders_parent_idx ON sys_file_folders (workspace_id, parent_id);

-- 2. 文件：hash 为内容 SHA-256，原始信息用于下载与展示。
CREATE TABLE sys_files (
    id bigint PRIMARY KEY,
    workspace_id bigint NOT NULL REFERENCES sys_workspaces (id) ON DELETE CASCADE,
    folder_id bigint REFERENCES sys_file_folders (id) ON DELETE RESTRICT,
    hash text NOT NULL,
    size_bytes bigint NOT NULL,
    content_type text,
    original_name text NOT NULL,
    object_key text NOT NULL,
    created_by bigint REFERENCES sys_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT sys_files_hash_check CHECK (hash ~ '^[0-9a-f]{64}$'),
    CONSTRAINT sys_files_size_check CHECK (size_bytes >= 0),
    CONSTRAINT sys_files_name_len_check CHECK (char_length(original_name) BETWEEN 1 AND 255),
    CONSTRAINT sys_files_name_ctrl_check CHECK (original_name !~ '[[:cntrl:]]')
);
CREATE UNIQUE INDEX sys_files_hash_key ON sys_files (workspace_id, hash);
CREATE INDEX sys_files_folder_idx ON sys_files (workspace_id, folder_id, created_at DESC);
CREATE INDEX sys_files_name_idx ON sys_files (workspace_id, lower(original_name));

-- 3. 菜单与按钮：文件管理页 + 上传 / 新建目录。
INSERT INTO sys_menus
    (id, workspace_id, parent_id, type, name, name_en, path, component, permission,
     icon, sort, visible, status, keep_alive, is_system)
VALUES
    (4194027, 4190209, 4194002, 'page', '文件管理', 'Files',
     '/system/file', '/system/file/index.vue', 'sys_file_read',
     'icon-park-outline:folder', 8, true, 'active', false, true),
    (4194190, 4190209, 4194027, 'button', '上传文件', 'Upload File', NULL, NULL,
     'sys_file_upload', NULL, 1, true, 'active', false, true),
    (4194191, 4190209, 4194027, 'button', '新建目录', 'Create Folder', NULL, NULL,
     'sys_file_folder_create', NULL, 2, true, 'active', false, true)
ON CONFLICT DO NOTHING;

-- 4. 授权：admin 拥有页面与按钮；operator 只拥有页面。
INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192001, id
FROM sys_menus
WHERE workspace_id = 4190209 AND id IN (4194027, 4194190, 4194191)
ON CONFLICT DO NOTHING;

INSERT INTO sys_role_menus (workspace_id, role_id, menu_id)
SELECT 4190209, 4192002, id
FROM sys_menus
WHERE workspace_id = 4190209 AND id = 4194027
ON CONFLICT DO NOTHING;

-- 5. 注释：与 repository 文档保持一致。
COMMENT ON TABLE sys_file_folders IS '文件目录树；同级名称不区分大小写唯一';
COMMENT ON TABLE sys_files IS '文件元数据；同工作区同 SHA-256 只保留一条记录';
COMMENT ON COLUMN sys_files.hash IS '内容 SHA-256，小写十六进制';
COMMENT ON COLUMN sys_files.object_key IS '对象存储键：files/{workspace_id}/{hash 前两位}/{hash}';
COMMENT ON COLUMN sys_files.original_name IS '首次上传的原始文件名，重复内容沿用该名称';
COMMENT ON COLUMN sys_files.content_type IS '首次上传声明的 MIME 类型';
COMMENT ON COLUMN sys_files.created_by IS '上传者；用户删除后置空';
