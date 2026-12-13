//! 缓存集成测试：读穿、精确失效与降级语义。
//!
//! 默认忽略，需要本地 Redis：
//! `REDIS_URL=redis://127.0.0.1:6379 cargo test -p lingsense-store --test cache -- --ignored`

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_store::{Cache, CacheScope, CacheSlot, NavigationAudience, RedisOps};

fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned())
}

async fn connect() -> Cache {
    let redis = RedisOps::connect(&redis_url())
        .await
        .expect("连接 Redis 失败");
    Cache::new(redis, 60)
}

fn next_id() -> SnowflakeId {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(1023).expect("valid node id"))
        .next_id()
}

#[tokio::test]
#[ignore = "需要本地 Redis"]
async fn navigation_reads_through_and_invalidates() {
    let cache = connect().await;
    let workspace_id = next_id();
    let slot = CacheSlot::Navigation {
        workspace_id,
        audience: NavigationAudience::Roles(vec![next_id(), next_id()]),
    };
    let loads = AtomicU64::new(0);

    let first: Vec<String> = cache
        .get_or_load(slot.clone(), || async {
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(vec!["menu".to_owned()])
        })
        .await
        .expect("首次读取失败");
    let second: Vec<String> = cache
        .get_or_load(slot.clone(), || async {
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(vec!["menu".to_owned()])
        })
        .await
        .expect("第二次读取失败");
    assert_eq!(first, second);
    assert_eq!(loads.load(Ordering::SeqCst), 1, "第二次应命中缓存");

    cache
        .invalidate(&[CacheScope::Navigation { workspace_id }])
        .await;
    let third: Vec<String> = cache
        .get_or_load(slot, || async {
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(vec!["menu".to_owned()])
        })
        .await
        .expect("失效后读取失败");
    assert_eq!(third, vec!["menu".to_owned()]);
    assert_eq!(loads.load(Ordering::SeqCst), 2, "失效后应重新加载");
}

#[tokio::test]
#[ignore = "需要本地 Redis"]
async fn dict_invalidation_only_clears_the_named_code() {
    let cache = connect().await;
    let workspace_id = next_id();
    let loads = AtomicU64::new(0);

    for code in ["sys_user_status", "sys_dept_type"] {
        let slot = CacheSlot::DictItems {
            workspace_id,
            code: code.to_owned(),
        };
        let items: Vec<String> = cache
            .get_or_load(slot, || async {
                loads.fetch_add(1, Ordering::SeqCst);
                Ok(vec![code.to_owned()])
            })
            .await
            .expect("首次读取失败");
        assert_eq!(items, vec![code.to_owned()]);
    }

    cache
        .invalidate(&[CacheScope::DictItems {
            workspace_id,
            code: "sys_user_status".to_owned(),
        }])
        .await;

    let reloaded: Vec<String> = cache
        .get_or_load(
            CacheSlot::DictItems {
                workspace_id,
                code: "sys_user_status".to_owned(),
            },
            || async {
                loads.fetch_add(1, Ordering::SeqCst);
                Ok(vec!["sys_user_status".to_owned()])
            },
        )
        .await
        .expect("失效后读取失败");
    assert_eq!(reloaded, vec!["sys_user_status".to_owned()]);
    assert_eq!(loads.load(Ordering::SeqCst), 3, "失效的编码应重新加载");

    let still_cached: Vec<String> = cache
        .get_or_load(
            CacheSlot::DictItems {
                workspace_id,
                code: "sys_dept_type".to_owned(),
            },
            || async {
                loads.fetch_add(1, Ordering::SeqCst);
                Ok(vec!["unexpected".to_owned()])
            },
        )
        .await
        .expect("读取未失效编码失败");
    assert_eq!(still_cached, vec!["sys_dept_type".to_owned()]);
    assert_eq!(loads.load(Ordering::SeqCst), 3, "其它编码不应被误删");

    cache
        .invalidate(&[CacheScope::DictItems {
            workspace_id,
            code: "sys_dept_type".to_owned(),
        }])
        .await;
}
