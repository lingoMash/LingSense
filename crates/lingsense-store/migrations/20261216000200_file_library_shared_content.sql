-- 文件库放宽内容去重：同内容可在多个目录/文件名下各有一条记录，按 hash 共享对象内容。
DROP INDEX IF EXISTS sys_files_hash_key;
CREATE INDEX sys_files_hash_idx ON sys_files (workspace_id, hash);

COMMENT ON TABLE sys_files IS '文件元数据；同工作区同内容可有多条记录，按 hash 共享对象内容';
COMMENT ON COLUMN sys_files.hash IS '内容 SHA-256，小写十六进制；同工作区同 hash 共享对象内容';
COMMENT ON COLUMN sys_files.content_type IS '上传声明的 MIME 类型';
COMMENT ON COLUMN sys_files.original_name IS '上传的原始文件名';
