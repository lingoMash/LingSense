//! 会话存储集成测试：需要本地 Redis。
//!
//! 默认忽略，运行方式：
//! `REDIS_URL=redis://:123123@localhost:6379 cargo test -p lingsense-auth --test session_store -- --ignored`
//!
//! 覆盖点：写入原子登记两处索引、单会话删除、整用户撤销、在线列表自愈读取。

use lingsense_auth::{RedisSessionStore, SessionStore};
use lingsense_core::id::SnowflakeId;
use lingsense_store::RedisOps;

const DEFAULT_URL: &str = "redis://:123123@localhost:6379";

fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

async fn session_store() -> RedisSessionStore {
    let redis = RedisOps::connect(&redis_url())
        .await
        .expect("创建 Redis 连接失败");
    RedisSessionStore::new(redis)
}

#[tokio::test]
#[ignore = "需要本地 Redis"]
async fn store_lists_and_revokes_sessions() {
    let store = session_store().await;
    // 固定测试用户，避免与其他用例或本地登录会话互相干扰。
    let user_id = SnowflakeId::from(4_190_001);
    store.revoke_user(user_id).await.expect("清理历史会话");

    store
        .store("session-test-a", user_id, br#"{"k":1}"#, 600)
        .await
        .expect("写入会话 A");
    store
        .store("session-test-b", user_id, br#"{"k":2}"#, 600)
        .await
        .expect("写入会话 B");

    let mut tokens = store.user_tokens(user_id).await.expect("读取用户会话索引");
    tokens.sort();
    assert_eq!(tokens, vec!["session-test-a", "session-test-b"]);

    let online = store.online().await.expect("读取在线会话索引");
    assert!(online.iter().any(|(hash, _)| hash == "session-test-a"));
    assert!(online.iter().any(|(hash, _)| hash == "session-test-b"));

    store
        .remove("session-test-a", user_id)
        .await
        .expect("删除会话 A");
    assert!(
        store
            .load("session-test-a")
            .await
            .expect("读取会话")
            .is_none()
    );
    assert!(
        !store
            .online()
            .await
            .expect("读取在线会话索引")
            .iter()
            .any(|(hash, _)| hash == "session-test-a")
    );

    let removed = store.revoke_user(user_id).await.expect("撤销全部会话");
    assert_eq!(removed, 1, "应只撤销剩余的一个会话");
    assert!(
        store
            .user_tokens(user_id)
            .await
            .expect("读取索引")
            .is_empty()
    );
    assert!(
        store
            .load("session-test-b")
            .await
            .expect("读取会话")
            .is_none()
    );
    assert!(
        !store
            .online()
            .await
            .expect("读取在线会话索引")
            .iter()
            .any(|(hash, _)| hash == "session-test-b")
    );
}
