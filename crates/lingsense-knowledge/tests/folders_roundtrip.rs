//! 目录前缀迁移 / 删除回归测试（非 ASCII 名称）；默认忽略，需要本地 MinIO 与访问凭据。
//!
//! `S3_ACCESS_KEY=... S3_SECRET_KEY=... \
//!  cargo test -p lingsense-knowledge --test folders_roundtrip -- --ignored`

use std::time::Duration;

use lingsense_knowledge::folders;
use lingsense_store::{BlobClient, StoreError};

async fn client() -> BlobClient {
    let endpoint =
        std::env::var("S3_ENDPOINT").unwrap_or_else(|_| "http://localhost:9000".to_owned());
    let bucket = std::env::var("S3_BUCKET").unwrap_or_else(|_| "lingsense".to_owned());
    let access_key = std::env::var("S3_ACCESS_KEY").expect("需要 S3_ACCESS_KEY");
    let secret_key = std::env::var("S3_SECRET_KEY").expect("需要 S3_SECRET_KEY");
    BlobClient::connect(
        &endpoint,
        &bucket,
        &access_key,
        &secret_key,
        Duration::from_secs(5),
    )
    .await
    .expect("连接 MinIO 失败")
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn moves_and_deletes_directory_prefix_with_non_ascii_names() {
    let blob = client().await;
    let base = "knowledge/4190208-verify-folders/验证知识库/";
    let old_category = format!("{base}旧分类/");
    let new_category = format!("{base}新分类/");
    let old_document = format!("{old_category}指南 文档.md");
    let new_document = format!("{new_category}指南 文档.md");
    let payload = "# 指南\n\n中文目录迁移与删除验证".as_bytes().to_vec();

    // 清理历史残留，保证重复运行稳定。
    let old_dirs = [old_category.clone()];
    let new_dirs = [new_category.clone()];
    let _ = folders::delete_directory_prefix(&blob, &old_category, &old_dirs).await;
    let _ = folders::delete_directory_prefix(&blob, &new_category, &new_dirs).await;

    blob.put_directory_marker(&old_category)
        .await
        .expect("写入旧分类目录占位失败");
    blob.put_bytes(&old_document, payload.clone())
        .await
        .expect("写入中文文档对象失败");

    folders::move_directory_prefix(&blob, &old_category, &new_category, &old_dirs)
        .await
        .expect("迁移中文分类目录失败");

    assert_eq!(
        blob.download_bytes(&new_document, 1024)
            .await
            .expect("新前缀下应可读取文档对象"),
        payload
    );
    assert!(
        matches!(
            blob.download(&old_document).await,
            Err(StoreError::BlobNotFound(_))
        ),
        "迁移后旧前缀文档对象应已删除"
    );
    assert!(
        blob.list_prefix(&old_category)
            .await
            .expect("列举旧前缀失败")
            .is_empty(),
        "迁移后旧前缀不应残留对象或占位"
    );

    folders::delete_directory_prefix(&blob, &new_category, &new_dirs)
        .await
        .expect("删除中文分类目录失败");
    assert!(
        matches!(
            blob.download(&new_document).await,
            Err(StoreError::BlobNotFound(_))
        ),
        "删除后文档对象应已清理"
    );
    assert!(
        blob.list_prefix(&new_category)
            .await
            .expect("列举新前缀失败")
            .is_empty(),
        "删除后新前缀不应残留对象或占位"
    );
}
