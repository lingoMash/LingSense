//! 对象存储目录镜像：知识库 / 分类与对象前缀一一对应。
//!
//! 目录占位对象为零字节且键以 `/` 结尾；对象列举会把占位对象表现为去掉尾斜杠的目录路径，
//! 因此迁移与删除时跳过零字节条目，并按数据库记录的目录前缀清单显式清理 / 重建占位对象。

use lingsense_store::{BlobClient, StoreError};

use crate::path::rebase_prefix;

/// 写入目录占位对象（幂等）。
pub async fn ensure_directory(blob: &BlobClient, prefix: &str) -> Result<(), StoreError> {
    blob.put_directory_marker(prefix).await
}

/// 删除单个目录占位对象（幂等）。
pub async fn remove_directory(blob: &BlobClient, prefix: &str) -> Result<(), StoreError> {
    blob.delete_directory_marker(prefix).await
}

/// 迁移目录前缀下的全部文件对象，并同步目录占位对象。
///
/// `old_prefix` / `new_prefix` 均以 `/` 结尾；`directory_prefixes` 为受影响的全部目录
/// （含根与被移动子树中的每一级分类），用于清理旧占位并写入新占位。
pub async fn move_directory_prefix(
    blob: &BlobClient,
    old_prefix: &str,
    new_prefix: &str,
    directory_prefixes: &[String],
) -> Result<(), StoreError> {
    if old_prefix == new_prefix {
        return Ok(());
    }
    let objects = blob.list_prefix(old_prefix).await?;
    for object in objects {
        // 零字节条目是目录占位对象，由下方显式处理。
        if object.size == 0 {
            continue;
        }
        let Some(relative) = object.key.strip_prefix(old_prefix) else {
            continue;
        };
        let target = format!("{new_prefix}{relative}");
        blob.copy(&object.key, &target).await?;
        blob.delete(&object.key).await?;
    }
    for prefix in directory_prefixes {
        blob.delete_directory_marker(prefix).await?;
        let rebased = rebase_prefix(prefix, old_prefix, new_prefix);
        blob.put_directory_marker(&rebased).await?;
    }
    Ok(())
}

/// 删除目录前缀下的全部文件对象与目录占位对象。
///
/// `directory_prefixes` 应包含根前缀与子树中的所有目录前缀。
pub async fn delete_directory_prefix(
    blob: &BlobClient,
    prefix: &str,
    directory_prefixes: &[String],
) -> Result<(), StoreError> {
    let objects = blob.list_prefix(prefix).await?;
    for object in objects {
        if object.size == 0 {
            continue;
        }
        blob.delete(&object.key).await?;
    }
    for directory in directory_prefixes {
        blob.delete_directory_marker(directory).await?;
    }
    blob.delete_directory_marker(prefix).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebases_directory_prefixes_for_folder_moves() {
        let old = "knowledge/1/kb/old/";
        let new = "knowledge/1/kb/new/";
        let prefixes = [
            old.to_owned(),
            format!("{old}child/"),
            "knowledge/1/kb/other/".to_owned(),
        ];
        let moved: Vec<String> = prefixes
            .iter()
            .map(|prefix| rebase_prefix(prefix, old, new))
            .collect();
        assert_eq!(moved[0], new);
        assert_eq!(moved[1], "knowledge/1/kb/new/child/");
        assert_eq!(moved[2], "knowledge/1/kb/other/");
    }
}
