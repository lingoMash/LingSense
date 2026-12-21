-- 工具来源约束补齐 script：业务脚本暴露 api 通道后由运行时对账自动登记到 sys_tools。

ALTER TABLE sys_tools DROP CONSTRAINT sys_tools_source_check;
ALTER TABLE sys_tools
    ADD CONSTRAINT sys_tools_source_check
    CHECK (source IN ('builtin', 'manual', 'script'));

COMMENT ON TABLE sys_tools IS '工具定义；管理端注册 / 启停，内置工具与脚本工具由对账补登';
COMMENT ON COLUMN sys_tools.source IS '来源：builtin 代码注册表 / manual 管理端注册 / script 业务脚本自动登记';
