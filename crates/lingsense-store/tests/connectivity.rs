//! 外部依赖连通性检查；默认忽略，需要本地 PostgreSQL 与 MinIO。
//!
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store -- --ignored connects_to_postgres`
//!
//! `S3_ACCESS_KEY=... S3_SECRET_KEY=... cargo test -p lingsense-store -- --ignored connects_to_minio`

use std::time::Duration;

use lingsense_core::id::IdGenerator;
use lingsense_store::{BlobClient, Database};
use sqlx::Connection;

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn connects_to_postgres() {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://lemon:lemon@localhost:5432/lingsense".to_owned());

    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("SELECT 1")
        .execute(&mut connection)
        .await
        .expect("直连查询失败");
    drop(connection);

    let database = Database::connect(&url, 2, IdGenerator::new(0).expect("valid node id"))
        .await
        .expect("创建连接池失败");
    let status = database.migrate().await.expect("执行迁移失败");
    assert!(status.applied >= 1, "至少应应用首个迁移");
    assert!(status.latest_version > 0, "迁移版本应大于 0");
    database.ping().await.expect("ping 失败");
}

#[tokio::test]
#[ignore = "需要本地 MinIO 与访问凭据"]
async fn connects_to_minio() {
    let endpoint =
        std::env::var("S3_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:9000".to_owned());
    let bucket = std::env::var("S3_BUCKET").unwrap_or_else(|_| "lingsense".to_owned());
    let access_key = std::env::var("S3_ACCESS_KEY").expect("需要 S3_ACCESS_KEY");
    let secret_key = std::env::var("S3_SECRET_KEY").expect("需要 S3_SECRET_KEY");

    let client = BlobClient::connect(
        &endpoint,
        &bucket,
        &access_key,
        &secret_key,
        Duration::from_secs(2),
    )
    .await
    .expect("连接 MinIO 失败");
    client.check().await.expect("MinIO 探活失败");
}
