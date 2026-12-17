-- 数据库列类型字典：脚本工作台「生成脚本包脚手架」列类型下拉的可选 PostgreSQL 类型。
INSERT INTO sys_dict_types (id, workspace_id, code, name, status, is_system, remark)
VALUES
    (4191007, 4190209, 'sys_db_column_type', '数据库列类型', 'active', true, '脚本工作台脚手架可选的 PostgreSQL 列类型');

INSERT INTO sys_dict_items
    (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
VALUES
    (4191180, 4190209, 4191007, '自增长整数', 'bigserial', 'default', 10, 'active', true),
    (4191181, 4190209, 4191007, '长整数', 'bigint', 'default', 20, 'active', true),
    (4191182, 4190209, 4191007, '整数', 'integer', 'default', 30, 'active', true),
    (4191183, 4190209, 4191007, '短整数', 'smallint', 'default', 40, 'active', true),
    (4191184, 4190209, 4191007, '文本', 'text', 'default', 50, 'active', true),
    (4191185, 4190209, 4191007, '短文本', 'varchar(64)', 'default', 60, 'active', true),
    (4191186, 4190209, 4191007, '长文本', 'varchar(255)', 'default', 70, 'active', true),
    (4191187, 4190209, 4191007, '布尔', 'boolean', 'default', 80, 'active', true),
    (4191188, 4190209, 4191007, '十进制数', 'numeric(18,2)', 'default', 90, 'active', true),
    (4191189, 4190209, 4191007, '浮点数', 'double precision', 'default', 100, 'active', true),
    (4191190, 4190209, 4191007, '日期', 'date', 'default', 110, 'active', true),
    (4191191, 4190209, 4191007, '时间戳', 'timestamptz', 'default', 120, 'active', true),
    (4191192, 4190209, 4191007, 'JSON', 'jsonb', 'default', 130, 'active', true),
    (4191193, 4190209, 4191007, 'UUID', 'uuid', 'default', 140, 'active', true),
    (4191194, 4190209, 4191007, '二进制', 'bytea', 'default', 150, 'active', true);
