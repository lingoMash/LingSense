//! MinIO 文件内容读写回归测试；默认忽略，需要本地 MinIO 与访问凭据。
//!
//! `S3_ACCESS_KEY=... S3_SECRET_KEY=... \
//!  cargo test -p lingsense-store --test blob_roundtrip -- --ignored`

use std::time::Duration;

use futures::StreamExt;
use lingsense_core::id::SnowflakeId;
use lingsense_store::{BlobClient, StoreError, file_object_key, pending_object_key};

const WORKSPACE: SnowflakeId = SnowflakeId::from_raw(4_190_209);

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

/// 读取完整对象内容。
async fn read_all(client: &BlobClient, key: &str) -> Vec<u8> {
    let mut download = client.download(key).await.expect("读取对象失败").stream;
    let mut collected = Vec::new();
    while let Some(chunk) = download.next().await {
        collected.extend_from_slice(&chunk.expect("读取分块失败"));
    }
    collected
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn uploads_downloads_copies_and_deletes_objects() {
    let client = client().await;
    let token = SnowflakeId::from_raw(9_000_000_001);
    let pending = pending_object_key(WORKSPACE, token);
    let hash = "ab".repeat(32);
    let final_key = file_object_key(WORKSPACE, &hash);

    // 超过一个分片阈值，覆盖 multipart 写路径。
    let payload = vec![7_u8; 9 * 1024 * 1024 + 123];
    let mut writer = client.writer(&pending).await.expect("打开上传失败");
    writer
        .write(&payload[..4 * 1024 * 1024])
        .await
        .expect("写入首个分块失败");
    writer
        .write(&payload[4 * 1024 * 1024..])
        .await
        .expect("写入剩余分块失败");
    writer.finish().await.expect("完成上传失败");

    assert_eq!(read_all(&client, &pending).await, payload);
    assert!(client.exists(&pending).await.expect("判断对象存在失败"));
    assert!(!client.exists(&final_key).await.expect("判断对象存在失败"));

    client
        .copy(&pending, &final_key)
        .await
        .expect("复制对象失败");
    client.delete(&pending).await.expect("删除临时对象失败");
    assert!(!client.exists(&pending).await.expect("判断对象存在失败"));
    assert!(client.exists(&final_key).await.expect("判断对象存在失败"));
    assert_eq!(read_all(&client, &final_key).await, payload);

    client.delete(&final_key).await.expect("删除对象失败");
    assert!(!client.exists(&final_key).await.expect("判断对象存在失败"));
    assert!(matches!(
        client.download(&final_key).await,
        Err(StoreError::BlobNotFound(_))
    ));
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn download_bytes_enforces_size_limit() {
    let client = client().await;
    let pending = pending_object_key(WORKSPACE, SnowflakeId::from_raw(9_000_000_003));
    let payload = b"limited".to_vec();
    let mut writer = client.writer(&pending).await.expect("打开上传失败");
    writer.write(&payload).await.expect("写入内容失败");
    writer.finish().await.expect("完成上传失败");

    assert_eq!(
        client
            .download_bytes(&pending, 64)
            .await
            .expect("读取对象失败"),
        payload
    );
    let error = client
        .download_bytes(&pending, 2)
        .await
        .expect_err("超出上限应失败");
    assert!(error.to_string().contains("exceeding limit"), "{error}");
    client.delete(&pending).await.expect("删除对象失败");
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn lists_and_deletes_non_ascii_keys() {
    let client = client().await;
    let prefix = "knowledge/4190208-verify-blob/验证研发部/";
    let key = format!("{prefix}指南 文档 #1.md");
    let payload = b"non-ascii-key".to_vec();
    client
        .put_directory_marker(prefix)
        .await
        .expect("写入目录占位失败");
    client
        .put_bytes(&key, payload.clone())
        .await
        .expect("写入中文键对象失败");

    let objects = client.list_prefix(prefix).await.expect("列举失败");
    let listed = objects
        .iter()
        .find(|object| object.key == key)
        .expect("列举应返回业务原始键");
    assert_eq!(listed.size, payload.len() as u64);

    // 用列举返回的键删除必须真正命中对象。
    client.delete(&listed.key).await.expect("删除对象失败");
    assert!(matches!(
        client.download(&key).await,
        Err(StoreError::BlobNotFound(_))
    ));
    client
        .delete_directory_marker(prefix)
        .await
        .expect("删除目录占位失败");
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn uploads_empty_objects() {
    let client = client().await;
    let pending = pending_object_key(WORKSPACE, SnowflakeId::from_raw(9_000_000_002));

    let writer = client.writer(&pending).await.expect("打开上传失败");
    writer.finish().await.expect("完成空文件上传失败");

    let download = client.download(&pending).await.expect("读取空文件失败");
    assert_eq!(download.size, 0);
    assert!(read_all(&client, &pending).await.is_empty());

    client.delete(&pending).await.expect("删除空文件失败");
}
