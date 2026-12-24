//! 对象存储键布局：知识库与分类的可读名称路径。
//!
//! 键布局统一由本模块生成，上层不直接拼装对象前缀；所有路径段都经名称校验。

use lingsense_core::id::SnowflakeId;
use lingsense_store::{StoreError, normalize_document_name, normalize_label};

/// 知识库在对象存储中的根目录名。
pub const KNOWLEDGE_ROOT: &str = "knowledge";
/// 文档上传暂存对象的根目录名；独立于知识库前缀，避免迁移与清理误扫。
pub const PENDING_ROOT: &str = "knowledge-pending";
/// 对象键最大字符数。
pub const MAX_OBJECT_KEY_CHARS: usize = 512;

/// 知识库根前缀：`knowledge/{workspace_id}/{知识库名}/`。
pub fn knowledge_base_prefix(workspace_id: SnowflakeId, name: &str) -> Result<String, StoreError> {
    let name = normalize_label(name, "name")?;
    let prefix = format!("{KNOWLEDGE_ROOT}/{}/{name}/", workspace_id.as_i64());
    ensure_key_length(&prefix)?;
    Ok(prefix)
}

/// 分类目录前缀：父前缀 + `{分类名}/`（父前缀为空时拒绝）。
pub fn category_prefix(parent_prefix: &str, name: &str) -> Result<String, StoreError> {
    let name = normalize_label(name, "name")?;
    let parent = parent_prefix.trim().trim_end_matches('/');
    if parent.is_empty() {
        return Err(StoreError::Invalid("parent prefix is empty".to_owned()));
    }
    let prefix = format!("{parent}/{name}/");
    ensure_key_length(&prefix)?;
    Ok(prefix)
}

/// 文档对象键：所属分类前缀 + 原始文件名。
pub fn document_object_key(
    category_prefix: &str,
    original_name: &str,
) -> Result<String, StoreError> {
    let name = normalize_document_name(original_name)?;
    let prefix = category_prefix.trim().trim_end_matches('/');
    if prefix.is_empty() {
        return Err(StoreError::Invalid("category prefix is empty".to_owned()));
    }
    let key = format!("{prefix}/{name}");
    ensure_key_length(&key)?;
    Ok(key)
}

/// 文档上传暂存键：`knowledge-pending/{workspace_id}/{token}`。
///
/// 上传先写唯一暂存键，文档行在事务内落库成功后再复制到分类目录下的最终键；
/// 重名冲突回滚时不会触碰既有文档的最终对象。
pub fn pending_document_key(workspace_id: SnowflakeId, token: SnowflakeId) -> String {
    format!(
        "{PENDING_ROOT}/{}/{}",
        workspace_id.as_i64(),
        token.as_i64()
    )
}

/// 把旧前缀下的对象键 / 目录前缀重定基到新前缀；不匹配旧前缀时原样返回。
pub fn rebase_prefix(value: &str, old_prefix: &str, new_prefix: &str) -> String {
    if value == old_prefix {
        return new_prefix.to_owned();
    }
    match value.strip_prefix(old_prefix) {
        Some(rest) => format!("{new_prefix}{rest}"),
        None => value.to_owned(),
    }
}

fn ensure_key_length(key: &str) -> Result<(), StoreError> {
    if key.chars().count() > MAX_OBJECT_KEY_CHARS {
        return Err(StoreError::Invalid(format!(
            "object key exceeds {MAX_OBJECT_KEY_CHARS} characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_base_category_and_document_keys() {
        let ws = SnowflakeId::from(4_190_209);
        let base = knowledge_base_prefix(ws, " 产品资料 ").expect("应合法");
        assert_eq!(base, "knowledge/4190209/产品资料/");
        let category = category_prefix(&base, "手册").expect("应合法");
        assert_eq!(category, "knowledge/4190209/产品资料/手册/");
        let nested = category_prefix(&category, "v1").expect("应合法");
        assert_eq!(nested, "knowledge/4190209/产品资料/手册/v1/");
        let key = document_object_key(&nested, "指南.md").expect("应合法");
        assert_eq!(key, "knowledge/4190209/产品资料/手册/v1/指南.md");
    }

    #[test]
    fn builds_pending_document_keys_outside_knowledge_root() {
        let ws = SnowflakeId::from(4_190_209);
        let key = pending_document_key(ws, SnowflakeId::from(77));
        assert_eq!(key, "knowledge-pending/4190209/77");
        assert!(!key.starts_with(&format!("{KNOWLEDGE_ROOT}/")));
    }

    #[test]
    fn rejects_invalid_names_and_empty_parent() {
        let ws = SnowflakeId::from(1);
        assert!(knowledge_base_prefix(ws, "a/b").is_err());
        assert!(knowledge_base_prefix(ws, "..").is_err());
        assert!(knowledge_base_prefix(ws, "").is_err());
        assert!(category_prefix("knowledge/1/a", "a\\b").is_err());
        assert!(category_prefix("/", "name").is_err());
        assert!(document_object_key("knowledge/1/a", "a/b.md").is_err());
        assert!(document_object_key("", "guide.md").is_err());
    }

    #[test]
    fn rebases_children_and_leaves_non_matches_untouched() {
        let old = "knowledge/1/kb/old/";
        let new = "knowledge/1/kb/new/";
        assert_eq!(
            rebase_prefix("knowledge/1/kb/old/sub/file.md", old, new),
            "knowledge/1/kb/new/sub/file.md"
        );
        assert_eq!(
            rebase_prefix("knowledge/1/kb/older/file.md", old, new),
            "knowledge/1/kb/older/file.md"
        );
        assert_eq!(rebase_prefix(old, old, new), "knowledge/1/kb/new/");
    }
}
