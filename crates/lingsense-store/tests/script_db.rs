//! 脚本数据库实现集成测试：事务回滚、按序执行、并发串行化与行类型转换。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `cargo test -p lingsense-store --test script_db -- --ignored`

use std::sync::Arc;
use std::time::{Duration, Instant};

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::script_db::{ScriptDb, ScriptSqlBatch};
use lingsense_store::{Database, PgScriptDb};
use serde_json::json;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

fn next_id() -> SnowflakeId {
    static IDS: std::sync::OnceLock<IdGenerator> = std::sync::OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .next_id()
}

async fn script_db() -> Arc<PgScriptDb> {
    let database = Database::connect(&database_url(), 5, IdGenerator::new(0).expect("node id"))
        .await
        .expect("connect database");
    database.migrate().await.expect("run migrations");
    Arc::new(PgScriptDb::new(database, tokio::runtime::Handle::current()))
}

/// 在阻塞线程中调用同步端口，避免在异步上下文中嵌套 block_on。
async fn run_blocking<T: Send + 'static>(operation: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(operation)
        .await
        .expect("blocking task")
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn apply_scripts_commits_all_and_rolls_back_on_failure() {
    let db = script_db().await;
    let suffix = next_id().as_i64();
    let ok_table = format!("script_sql_ok_{suffix}");
    let rollback_table = format!("script_sql_rollback_{suffix}");
    let batches = vec![
        ScriptSqlBatch {
            script_id: "demo_first".to_owned(),
            sql: format!("CREATE TABLE IF NOT EXISTS {ok_table} (id bigint PRIMARY KEY);"),
        },
        ScriptSqlBatch {
            script_id: "demo_second".to_owned(),
            sql: format!(
                "CREATE TABLE IF NOT EXISTS {ok_table} (id bigint PRIMARY KEY);\nCREATE TABLE IF NOT EXISTS {rollback_table} (id bigint);"
            ),
        },
    ];
    let apply = {
        let db = Arc::clone(&db);
        run_blocking(move || db.apply_scripts(&batches)).await
    };
    apply.expect("apply scripts succeeds");

    {
        let db = Arc::clone(&db);
        let ok_table = ok_table.clone();
        let rollback_table = rollback_table.clone();
        run_blocking(move || {
            let _ = db.exec(&format!("DROP TABLE IF EXISTS {ok_table}"), &[]);
            let _ = db.exec(&format!("DROP TABLE IF EXISTS {rollback_table}"), &[]);
        })
        .await;
    }

    let failing = vec![
        ScriptSqlBatch {
            script_id: "demo_first".to_owned(),
            sql: format!("CREATE TABLE IF NOT EXISTS {rollback_table} (id bigint);"),
        },
        ScriptSqlBatch {
            script_id: "demo_broken".to_owned(),
            sql: "CREATE TABL broken (".to_owned(),
        },
    ];
    let error = {
        let db = Arc::clone(&db);
        run_blocking(move || db.apply_scripts(&failing)).await
    }
    .expect_err("broken sql must fail");
    assert!(error.message.contains("demo_broken"), "{}", error.message);

    let exists = {
        let db = Arc::clone(&db);
        let rollback_table = rollback_table.clone();
        run_blocking(move || {
            db.query(
                "SELECT to_regclass($1) IS NOT NULL AS present",
                &[json!(rollback_table)],
            )
        })
        .await
    }
    .expect("query table presence");
    assert_eq!(exists[0]["present"], json!(false), "失败批次必须整体回滚");

    {
        let db = Arc::clone(&db);
        let rollback_table = rollback_table.clone();
        run_blocking(move || {
            let _ = db.exec(&format!("DROP TABLE IF EXISTS {rollback_table}"), &[]);
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn apply_scripts_serializes_concurrent_loads() {
    let db = script_db().await;
    let started = Instant::now();
    let first = {
        let db = Arc::clone(&db);
        tokio::spawn(run_blocking(move || {
            db.apply_scripts(&[ScriptSqlBatch {
                script_id: "demo_sleep_a".to_owned(),
                sql: "SELECT pg_sleep(0.25)".to_owned(),
            }])
        }))
    };
    let second = {
        let db = Arc::clone(&db);
        tokio::spawn(run_blocking(move || {
            db.apply_scripts(&[ScriptSqlBatch {
                script_id: "demo_sleep_b".to_owned(),
                sql: "SELECT pg_sleep(0.25)".to_owned(),
            }])
        }))
    };
    first.await.expect("join first").expect("first succeeds");
    second.await.expect("join second").expect("second succeeds");
    assert!(
        started.elapsed() >= Duration::from_millis(450),
        "并发装载必须被事务级锁串行化"
    );
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn query_and_exec_convert_common_types() {
    let db = script_db().await;
    let result = {
        let db = Arc::clone(&db);
        run_blocking(move || {
            db.query(
                "SELECT true AS flag, 1::int2 AS small, 2::int4 AS n, 3::int8 AS big, 1.5::float8 AS f, 'hi'::text AS text, '{\"a\":1}'::jsonb AS data, DATE '2026-01-02' AS d, NULL::text AS empty, $1::int8 AS echo",
                &[json!(7)],
            )
        })
        .await
    }
    .expect("query succeeds");
    assert_eq!(result[0]["flag"], json!(true));
    assert_eq!(result[0]["small"], json!(1));
    assert_eq!(result[0]["n"], json!(2));
    assert_eq!(result[0]["big"], json!(3));
    assert_eq!(result[0]["f"], json!(1.5));
    assert_eq!(result[0]["text"], json!("hi"));
    assert_eq!(result[0]["data"], json!({ "a": 1 }));
    assert_eq!(result[0]["d"], json!("2026-01-02"));
    assert!(result[0]["empty"].is_null());
    assert_eq!(result[0]["echo"], json!(7));

    let table = format!("script_db_types_{}", next_id().as_i64());
    let affected = {
        let db = Arc::clone(&db);
        let table = table.clone();
        run_blocking(move || {
            db.exec(
                &format!("CREATE TABLE IF NOT EXISTS {table} (id bigint)"),
                &[],
            )
        })
        .await
    }
    .expect("exec create table");
    assert_eq!(affected, 0);
    let affected = {
        let db = Arc::clone(&db);
        let table = table.clone();
        run_blocking(move || {
            db.exec(
                &format!("INSERT INTO {table} (id) VALUES ($1), ($2)"),
                &[json!(1), json!(2)],
            )
        })
        .await
    }
    .expect("exec insert");
    assert_eq!(affected, 2);
    {
        let db = Arc::clone(&db);
        run_blocking(move || {
            let _ = db.exec(&format!("DROP TABLE IF EXISTS {table}"), &[]);
        })
        .await;
    }

    let unsupported = {
        let db = Arc::clone(&db);
        run_blocking(move || db.query("SELECT 1.5::numeric AS amount", &[])).await
    }
    .expect_err("numeric must be reported");
    assert!(
        unsupported.message.contains("amount"),
        "{}",
        unsupported.message
    );
    assert!(
        unsupported.message.contains("NUMERIC"),
        "{}",
        unsupported.message
    );
}
