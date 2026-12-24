//! 知识库模型解析与调用：从全局设置读取模型选择，经模型调用网关解析运行时配置并执行
//! 对话 / 文档解析 / 语音转写 / 嵌入调用；同时提供关系抽取提示词与结果归一化。

use lingsense_core::id::SnowflakeId;
use lingsense_gateway::{
    ChatImage, ChatRequest, ModelGateway, ModelResolveError, ModelRuntimeConfig,
};
use lingsense_store::{Database, KbRepository, WorkspaceScope};

use crate::KnowledgeDeps;
use crate::error::KnowledgeError;

/// 知识库模型运行时配置（模型调用网关运行时配置的统一别名）。
pub type ResolvedModel = ModelRuntimeConfig;
/// 关系抽取输入文本最大字符数。
pub const RELATION_INPUT_CHARS: usize = 12_000;
/// 实体名称最大字符数。
const MAX_ENTITY_NAME_CHARS: usize = 128;
/// 实体 / 关系类型最大字符数。
const MAX_KIND_CHARS: usize = 64;
/// 说明最大字符数。
const MAX_DESCRIPTION_CHARS: usize = 500;
/// 抽取实体数量上限。
const MAX_ENTITIES: usize = 80;
/// 抽取关系数量上限。
const MAX_RELATIONS: usize = 160;
/// 缺失端点的补全实体类型。
const FALLBACK_ENTITY_KIND: &str = "未分类";

/// 图片理解提示词。
pub const IMAGE_DESCRIPTION_PROMPT: &str = "请用中文详细描述这张图片的内容；若包含文字、表格、图表或界面，请完整提取其文字与结构（表格用 Markdown 表示）。只输出描述内容，不要输出解释。";

/// 抽取出的实体。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExtractedEntity {
    /// 实体名。
    pub name: String,
    /// 实体类型。
    #[serde(rename = "type", default)]
    pub kind: String,
    /// 简要说明。
    #[serde(default)]
    pub description: String,
}

/// 抽取出的关系。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExtractedRelation {
    /// 头实体名。
    pub source: String,
    /// 关系类型。
    #[serde(rename = "type", default)]
    pub kind: String,
    /// 尾实体名。
    pub target: String,
    /// 关系说明。
    #[serde(default)]
    pub description: String,
}

/// 单篇文档的抽取结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExtractedGraph {
    /// 实体列表。
    #[serde(default)]
    pub entities: Vec<ExtractedEntity>,
    /// 关系列表。
    #[serde(default)]
    pub relations: Vec<ExtractedRelation>,
}

/// 读取全局设置中的对话模型并经网关解析为运行时配置。
pub async fn resolve_chat_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<ResolvedModel, KnowledgeError> {
    let settings = KbRepository::new(&deps.database, scope)
        .find_settings()
        .await?;
    let model_id = settings
        .and_then(|settings| settings.chat_model_id)
        .ok_or_else(|| {
            KnowledgeError::NotConfigured("knowledge chat model is not configured".to_owned())
        })?;
    resolve_model(deps, scope, model_id, "chat").await
}

/// 读取全局设置中的嵌入模型并经网关解析为运行时配置。
pub async fn resolve_embedding_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<ResolvedModel, KnowledgeError> {
    let settings = KbRepository::new(&deps.database, scope)
        .find_settings()
        .await?;
    let model_id = settings
        .and_then(|settings| settings.embedding_model_id)
        .ok_or_else(|| {
            KnowledgeError::NotConfigured("knowledge embedding model is not configured".to_owned())
        })?;
    resolve_model(deps, scope, model_id, "embedding").await
}

/// 读取全局设置中的文档解析模型并经网关解析为运行时配置；未配置时返回 `None`。
pub async fn resolve_parse_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<Option<ResolvedModel>, KnowledgeError> {
    resolve_optional_model(deps, scope, "parse").await
}

/// 读取全局设置中的语音识别模型并经网关解析为运行时配置；未配置时返回 `None`。
pub async fn resolve_transcription_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
) -> Result<Option<ResolvedModel>, KnowledgeError> {
    resolve_optional_model(deps, scope, "transcription").await
}

/// 按模型类型读取可选的全局设置模型；配置了但不可用时返回未配置错误。
async fn resolve_optional_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
    expected_type: &str,
) -> Result<Option<ResolvedModel>, KnowledgeError> {
    let settings = KbRepository::new(&deps.database, scope)
        .find_settings()
        .await?;
    let model_id = match expected_type {
        "parse" => settings.and_then(|settings| settings.parse_model_id),
        "transcription" => settings.and_then(|settings| settings.transcription_model_id),
        other => {
            return Err(KnowledgeError::Invalid(format!(
                "unsupported optional model type: {other}"
            )));
        }
    };
    match model_id {
        Some(model_id) => resolve_model(deps, scope, model_id, expected_type)
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// 校验设置里选择的模型可用：存在、启用、类型匹配、所属连接启用且协议族支持。
pub async fn validate_model_choice(
    gateway: &ModelGateway,
    database: &Database,
    scope: &WorkspaceScope,
    model_id: SnowflakeId,
    expected_type: &str,
) -> Result<(), KnowledgeError> {
    gateway
        .resolve_model(database, scope, model_id, expected_type)
        .await
        .map(|_| ())
        .map_err(|error| KnowledgeError::Invalid(error.to_string()))
}

/// 按模型 ID 经网关解析运行时配置。
async fn resolve_model(
    deps: &KnowledgeDeps,
    scope: &WorkspaceScope,
    model_id: SnowflakeId,
    expected_type: &str,
) -> Result<ResolvedModel, KnowledgeError> {
    deps.gateway
        .resolve_model(&deps.database, scope, model_id, expected_type)
        .await
        .map_err(|error| map_resolve_error(error, expected_type))
}

/// 把网关模型解析错误映射为知识库领域错误，保持既有未配置提示口径。
fn map_resolve_error(error: ModelResolveError, expected_type: &str) -> KnowledgeError {
    match error {
        ModelResolveError::Store(error) => KnowledgeError::Store(error),
        ModelResolveError::ModelMissing => KnowledgeError::NotConfigured(format!(
            "knowledge {expected_type} model is not configured"
        )),
        ModelResolveError::ModelDisabled => {
            KnowledgeError::NotConfigured(format!("knowledge {expected_type} model is disabled"))
        }
        ModelResolveError::TypeMismatch { .. } => KnowledgeError::NotConfigured(format!(
            "selected {expected_type} model has an unexpected model type"
        )),
        ModelResolveError::ConnectionMissing => KnowledgeError::NotConfigured(format!(
            "model connection for knowledge {expected_type} model is missing"
        )),
        ModelResolveError::ConnectionDisabled => KnowledgeError::NotConfigured(format!(
            "model connection for knowledge {expected_type} model is disabled"
        )),
        ModelResolveError::FormatUnsupported { message } => KnowledgeError::NotConfigured(message),
    }
}

/// 经网关调用对话模型并收集完整文本输出。
pub async fn complete_chat(
    gateway: &ModelGateway,
    endpoint: &ResolvedModel,
    prompt: &str,
    images: &[ChatImage],
    max_tokens: Option<u64>,
) -> Result<String, KnowledgeError> {
    let request = ChatRequest {
        prompt: prompt.to_owned(),
        images: images.to_vec(),
        max_tokens,
        temperature: Some(0.0),
    };
    let completion = gateway.complete_chat(endpoint, request).await?;
    Ok(completion.text.trim().to_owned())
}

/// 用视觉对话模型理解图片，返回描述文本。
pub async fn describe_image(
    gateway: &ModelGateway,
    endpoint: &ResolvedModel,
    media_type: &str,
    base64: String,
) -> Result<String, KnowledgeError> {
    let text = complete_chat(
        gateway,
        endpoint,
        IMAGE_DESCRIPTION_PROMPT,
        &[ChatImage {
            media_type: media_type.to_owned(),
            base64,
        }],
        Some(1024),
    )
    .await?;
    if text.is_empty() {
        return Err(KnowledgeError::Parse(
            "vision model returned an empty description".to_owned(),
        ));
    }
    Ok(text)
}

/// 经网关调用外部文档解析服务，把文件转为 Markdown 文本（保留服务返回的空文本，由调用方判定失败）。
pub async fn parse_with_docling(
    gateway: &ModelGateway,
    endpoint: &ResolvedModel,
    file_name: &str,
    bytes: &[u8],
) -> Result<String, KnowledgeError> {
    Ok(gateway
        .parse_document(endpoint, file_name, bytes)
        .await?
        .trim()
        .to_owned())
}

/// 经网关调用语音识别模型，把音视频转写为文本。
pub async fn transcribe_media(
    gateway: &ModelGateway,
    endpoint: &ResolvedModel,
    file_name: &str,
    bytes: &[u8],
) -> Result<String, KnowledgeError> {
    Ok(gateway
        .transcribe(endpoint, file_name, bytes)
        .await?
        .trim()
        .to_owned())
}

/// 构造关系抽取提示词（输入截断到固定字符数）。
pub fn relation_extraction_prompt(text: &str) -> String {
    let truncated: String = text.chars().take(RELATION_INPUT_CHARS).collect();
    format!(
        "你是知识图谱抽取助手。请从下面的文档内容中抽取实体与关系，并严格只输出一个 JSON 对象，不要输出解释或代码围栏。\n\
         JSON 结构：{{\"entities\":[{{\"name\":\"实体名\",\"type\":\"实体类型\",\"description\":\"简要说明\"}}],\"relations\":[{{\"source\":\"头实体名\",\"type\":\"关系类型\",\"target\":\"尾实体名\",\"description\":\"关系说明\"}}]}}\n\
         要求：实体名与关系中的 source/target 必须完全一致；relations 的 source 与 target 必须是 entities 中出现过的 name；没有可抽取内容时返回 {{\"entities\":[],\"relations\":[]}}。\n\n\
         文档内容：\n{truncated}"
    )
}

/// 解析并归一化模型返回的关系抽取 JSON：去除代码围栏、截断字段、去重并补全缺失端点。
pub fn parse_relation_json(response: &str) -> Result<ExtractedGraph, KnowledgeError> {
    let value = extract_json_object(response).ok_or_else(|| {
        KnowledgeError::Parse("relation extraction did not return a JSON object".to_owned())
    })?;
    let mut parsed: ExtractedGraph = serde_json::from_str(value).map_err(|error| {
        KnowledgeError::Parse(format!(
            "relation extraction returned invalid JSON: {error}"
        ))
    })?;
    let mut entities: Vec<ExtractedEntity> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for entity in parsed.entities.drain(..) {
        let name = truncate_chars(entity.name.trim(), MAX_ENTITY_NAME_CHARS);
        if name.is_empty() {
            continue;
        }
        let kind = {
            let kind = truncate_chars(entity.kind.trim(), MAX_KIND_CHARS);
            if kind.is_empty() {
                FALLBACK_ENTITY_KIND.to_owned()
            } else {
                kind
            }
        };
        if !seen.insert(name.clone()) {
            continue;
        }
        entities.push(ExtractedEntity {
            name,
            kind,
            description: truncate_chars(entity.description.trim(), MAX_DESCRIPTION_CHARS),
        });
        if entities.len() >= MAX_ENTITIES {
            break;
        }
    }
    let mut relations: Vec<ExtractedRelation> = Vec::new();
    let mut seen_relations = std::collections::BTreeSet::new();
    for relation in parsed.relations.drain(..) {
        let source = truncate_chars(relation.source.trim(), MAX_ENTITY_NAME_CHARS);
        let target = truncate_chars(relation.target.trim(), MAX_ENTITY_NAME_CHARS);
        if source.is_empty() || target.is_empty() {
            continue;
        }
        let kind = {
            let kind = truncate_chars(relation.kind.trim(), MAX_KIND_CHARS);
            if kind.is_empty() {
                "相关".to_owned()
            } else {
                kind
            }
        };
        let description = truncate_chars(relation.description.trim(), MAX_DESCRIPTION_CHARS);
        for endpoint in [&source, &target] {
            if seen.insert(endpoint.clone()) {
                entities.push(ExtractedEntity {
                    name: endpoint.clone(),
                    kind: FALLBACK_ENTITY_KIND.to_owned(),
                    description: String::new(),
                });
            }
        }
        if !seen_relations.insert((source.clone(), kind.clone(), target.clone())) {
            continue;
        }
        relations.push(ExtractedRelation {
            source,
            kind,
            target,
            description,
        });
        if relations.len() >= MAX_RELATIONS {
            break;
        }
    }
    Ok(ExtractedGraph {
        entities,
        relations,
    })
}

/// 从模型输出中截取首个 `{` 到末个 `}` 的对象文本，忽略代码围栏与前后说明。
fn extract_json_object(response: &str) -> Option<&str> {
    let start = response.find('{')?;
    let end = response.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&response[start..=end])
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_wrapped_in_code_fence_and_normalizes() {
        let response = "```json\n{\"entities\":[{\"name\":\" Rust \",\"type\":\"语言\",\"description\":\"系统编程语言\"},{\"name\":\"Rust\",\"type\":\"重复\",\"description\":\"忽略\"}],\"relations\":[{\"source\":\"Rust\",\"type\":\"用于\",\"target\":\"LingSense\",\"description\":\"后端语言\"},{\"source\":\"\",\"type\":\"忽略\",\"target\":\"x\"}]}\n```";
        let graph = parse_relation_json(response).expect("应成功");
        assert_eq!(graph.entities.len(), 2);
        assert_eq!(graph.entities[0].name, "Rust");
        assert_eq!(graph.entities[1].name, "LingSense");
        assert_eq!(graph.entities[1].kind, FALLBACK_ENTITY_KIND);
        assert_eq!(graph.relations.len(), 1);
        assert_eq!(graph.relations[0].target, "LingSense");
    }

    #[test]
    fn rejects_non_json_response() {
        assert!(matches!(
            parse_relation_json("无法抽取"),
            Err(KnowledgeError::Parse(_))
        ));
        assert!(matches!(
            parse_relation_json("{\"entities\": \"bad\"}"),
            Err(KnowledgeError::Parse(_))
        ));
    }

    #[test]
    fn accepts_missing_arrays_as_empty_graph() {
        let graph = parse_relation_json("{\"entities\":[]}").expect("应成功");
        assert!(graph.entities.is_empty());
        assert!(graph.relations.is_empty());
    }

    #[test]
    fn maps_gateway_resolve_errors_to_not_configured() {
        let cases = [
            (
                ModelResolveError::ModelMissing,
                "knowledge chat model is not configured",
            ),
            (
                ModelResolveError::ModelDisabled,
                "knowledge chat model is disabled",
            ),
            (
                ModelResolveError::TypeMismatch {
                    expected_type: "chat".to_owned(),
                },
                "selected chat model has an unexpected model type",
            ),
            (
                ModelResolveError::ConnectionMissing,
                "model connection for knowledge chat model is missing",
            ),
            (
                ModelResolveError::ConnectionDisabled,
                "model connection for knowledge chat model is disabled",
            ),
        ];
        for (error, expected) in cases {
            match map_resolve_error(error, "chat") {
                KnowledgeError::NotConfigured(message) => assert_eq!(message, expected),
                other => panic!("应映射为未配置错误：{other:?}"),
            }
        }
        let format = map_resolve_error(
            ModelResolveError::FormatUnsupported {
                message: "bad format".to_owned(),
            },
            "chat",
        );
        assert!(
            matches!(format, KnowledgeError::NotConfigured(message) if message == "bad format")
        );
    }

    #[test]
    fn truncates_relation_input_text() {
        let text = "x".repeat(RELATION_INPUT_CHARS + 10);
        let prompt = relation_extraction_prompt(&text);
        assert!(!prompt.contains(&"x".repeat(RELATION_INPUT_CHARS + 1)));
        assert!(prompt.contains(&"x".repeat(RELATION_INPUT_CHARS)));
    }
}
