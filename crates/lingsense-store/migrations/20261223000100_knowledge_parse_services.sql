-- 知识库入库解析能力扩展：模型连接新增 docling 协议族、模型类型字典新增文档解析与语音识别、
-- 知识库全局设置新增文档解析模型与语音识别模型。
-- 字典项 ID 续取 4191205–4191206（model_type 字典 4191071 已用至 4191204）。

-- 1. 模型连接协议族允许 docling（Docling Serve 文档解析服务）。
ALTER TABLE sys_model_connections
    DROP CONSTRAINT sys_model_connections_format_check;
ALTER TABLE sys_model_connections
    ADD CONSTRAINT sys_model_connections_format_check CHECK (
        format IN ('openai', 'anthropic', 'gemini', 'docling')
    );

COMMENT ON COLUMN sys_model_connections.format IS '协议族：openai / anthropic / gemini / docling（Docling Serve 文档解析服务）';

-- 2. 模型类型字典新增「文档解析」与「语音识别」。
INSERT INTO sys_dict_items
    (id, workspace_id, type_id, label, value, tag_type, sort, status, is_system)
VALUES
    (4191205, 4190209, 4191071, '文档解析', 'parse', 'default', 60, 'active', true),
    (4191206, 4190209, 4191071, '语音识别', 'transcription', 'default', 70, 'active', true);

UPDATE sys_dict_types
SET remark = '对话 / 嵌入 / 重排 / 图像生成 / 语音 / 文档解析 / 语音识别'
WHERE id = 4191071;

-- 3. 全局知识库模型设置新增文档解析模型与语音识别模型。
ALTER TABLE kb_settings
    ADD COLUMN parse_model_id bigint REFERENCES sys_models (id) ON DELETE SET NULL,
    ADD COLUMN transcription_model_id bigint REFERENCES sys_models (id) ON DELETE SET NULL;

COMMENT ON TABLE kb_settings IS '全局知识库模型设置：对话模型（图片理解 / 关系抽取）、嵌入模型、文档解析模型与语音识别模型';
COMMENT ON COLUMN kb_settings.parse_model_id IS '文档解析模型（OCR / 表格 / 公式）；模型删除后置空';
COMMENT ON COLUMN kb_settings.transcription_model_id IS '语音识别模型（音视频转写）；模型删除后置空';
