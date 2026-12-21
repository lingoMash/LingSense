//! 已编译脚本单元与对外摘要。

use rhai::AST;
use serde::Serialize;

use crate::manifest::ScriptManifest;

/// 一个已编译的脚本单元；AST 在进程内缓存并复用。
pub(crate) struct ScriptUnit {
    /// 清单。
    pub manifest: ScriptManifest,
    /// 编译产物。
    pub ast: AST,
}

impl ScriptUnit {
    /// 生成对系统脚本可见的摘要。
    pub fn summary(&self) -> ScriptSummary {
        ScriptSummary {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            name_en: self.manifest.name_en.clone(),
            version: self.manifest.version.clone(),
            kind: self.manifest.kind,
            description: self.manifest.description.clone(),
            description_en: self.manifest.description_en.clone(),
            entry: self.manifest.entry().to_owned(),
            entries: self
                .manifest
                .entries()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            requires: self.manifest.requires.clone(),
            exposure: self
                .manifest
                .exposure
                .iter()
                .map(|exposure| exposure.as_str().to_owned())
                .collect(),
            require_encryption: self.manifest.require_encryption,
            load_order: self.manifest.load_order,
            tool_parameters: self
                .manifest
                .tool
                .as_ref()
                .and_then(|tool| tool.parameters.clone()),
        }
    }
}

/// 脚本摘要：`script.list()` 与 `GET /api/v1/scripts` 的共同结构。
#[derive(Debug, Clone, Serialize)]
pub struct ScriptSummary {
    /// 脚本 ID。
    pub id: String,
    /// 中文名称。
    pub name: String,
    /// 英文名称。
    pub name_en: Option<String>,
    /// 版本。
    pub version: String,
    /// 类型。
    pub kind: crate::manifest::ScriptKind,
    /// 中文说明。
    pub description: String,
    /// 英文说明。
    pub description_en: Option<String>,
    /// 默认入口。
    pub entry: String,
    /// 可调用入口。
    pub entries: Vec<String>,
    /// 依赖脚本。
    pub requires: Vec<String>,
    /// 暴露通道。
    pub exposure: Vec<String>,
    /// 业务接口（`invoke` / `schema`）是否强制加密传输。
    pub require_encryption: bool,
    /// 加载排序值。
    pub load_order: i32,
    /// 工具参数 JSON Schema（来自清单 `[tool].parameters`）。
    pub tool_parameters: Option<serde_json::Value>,
}
