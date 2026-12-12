//! 外部依赖连通性检查；默认忽略，需要本地 PostgreSQL。
//!
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store -- --ignored connects_to_postgres`

use lingsense_store::Database;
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

    let database = Database::connect(&url, 2).await.expect("创建连接池失败");
    let status = database.migrate().await.expect("执行迁移失败");
    assert_eq!(status.latest_version, 0);
    database.ping().await.expect("ping 失败");
}
