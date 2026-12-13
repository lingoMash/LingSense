//! 业务缓存：统一键规范、读穿与提交后精确失效。
//!
//! - Redis 只存可重建数据；缓存读写失败时降级回源（PLAN 关键决策）。
//! - 失效发生在数据库事务提交之后，失败只记录日志，不回滚已提交的业务写（AGENTS 03）。
//! - 会话等强一致数据不走本模块，直接使用 [`crate::RedisOps`]。

use std::future::Future;

use lingsense_core::id::SnowflakeId;
use metrics::counter;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::StoreError;
use crate::redis::RedisOps;

/// 键命名空间版本；键布局变更时递增，旧键随过期时间自然淘汰。
const KEY_PREFIX: &str = "lingsense:cache:v1";
/// 导航索引的过期时间倍数：索引必须覆盖成员键的完整生命周期。
const INDEX_TTL_FACTOR: u64 = 2;

/// 导航缓存观众。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationAudience {
    /// 超级管理员：不按角色裁剪。
    SuperAdmin,
    /// 普通用户：角色集合，键内排序去重。
    Roles(Vec<SnowflakeId>),
}

impl NavigationAudience {
    /// 键内片段；角色集合先排序去重，保证同一批角色命中同一键。
    fn key_segment(&self) -> String {
        match self {
            Self::SuperAdmin => "all".to_owned(),
            Self::Roles(ids) => {
                let mut ids = ids.clone();
                ids.sort_unstable();
                ids.dedup();
                let joined = ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("roles:{joined}")
            }
        }
    }
}

/// 可缓存的业务视图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheSlot {
    /// 导航菜单：按工作区与观众区分。
    Navigation {
        /// 工作区。
        workspace_id: SnowflakeId,
        /// 观众。
        audience: NavigationAudience,
    },
    /// 运行时字典项：按工作区与字典编码区分。
    DictItems {
        /// 工作区。
        workspace_id: SnowflakeId,
        /// 字典编码。
        code: String,
    },
}

impl CacheSlot {
    /// 视图名，用于指标标签。
    fn view(&self) -> &'static str {
        match self {
            Self::Navigation { .. } => "navigation",
            Self::DictItems { .. } => "dict_items",
        }
    }

    /// 数据键；键规范只在本模块内定义。
    fn key(&self) -> String {
        match self {
            Self::Navigation {
                workspace_id,
                audience,
            } => format!(
                "{KEY_PREFIX}:{}:nav:{}",
                workspace_id,
                audience.key_segment()
            ),
            Self::DictItems { workspace_id, code } => {
                format!("{KEY_PREFIX}:{}:dict:{code}", workspace_id)
            }
        }
    }

    /// 导航视图需要登记到工作区索引，其余视图按单键精确失效。
    fn index_key(&self) -> Option<String> {
        match self {
            Self::Navigation { workspace_id, .. } => Some(navigation_index_key(*workspace_id)),
            Self::DictItems { .. } => None,
        }
    }
}

/// 失效范围；导航按工作区覆盖全部观众。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheScope {
    /// 失效该工作区全部导航视图。
    Navigation {
        /// 工作区。
        workspace_id: SnowflakeId,
    },
    /// 失效单个字典编码的运行时视图。
    DictItems {
        /// 工作区。
        workspace_id: SnowflakeId,
        /// 字典编码。
        code: String,
    },
}

/// 业务缓存句柄。
#[derive(Clone)]
pub struct Cache {
    redis: RedisOps,
    ttl_seconds: u64,
}

impl Cache {
    /// 由 Redis 句柄与统一过期时间构造。
    pub fn new(redis: RedisOps, ttl_seconds: u64) -> Self {
        Self {
            redis,
            ttl_seconds: ttl_seconds.max(1),
        }
    }

    /// 探活；供就绪探针复用。
    pub async fn ping(&self) -> Result<(), StoreError> {
        self.redis.ping().await
    }

    /// 读穿：命中返回缓存值；未命中执行 `load` 并回填。
    ///
    /// Redis 读、写与序列化失败都只记录日志并降级为直接返回 `load` 的结果；
    /// 只有 `load` 自身的错误会向上返回。
    pub async fn get_or_load<T, F, Fut>(&self, slot: CacheSlot, load: F) -> Result<T, StoreError>
    where
        T: Serialize + DeserializeOwned,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, StoreError>>,
    {
        let view = slot.view();
        let key = slot.key();
        match self.redis.get_bytes(&key).await {
            Ok(Some(payload)) => match serde_json::from_slice::<T>(&payload) {
                Ok(value) => {
                    counter!("lingsense_cache_requests_total", "view" => view, "result" => "hit")
                        .increment(1);
                    return Ok(value);
                }
                Err(error) => {
                    counter!("lingsense_cache_errors_total", "op" => "decode").increment(1);
                    tracing::warn!(
                        error = %error,
                        key = %key,
                        "failed to decode cached value; reloading"
                    );
                }
            },
            Ok(None) => {
                counter!("lingsense_cache_requests_total", "view" => view, "result" => "miss")
                    .increment(1);
            }
            Err(error) => {
                counter!("lingsense_cache_requests_total", "view" => view, "result" => "degraded")
                    .increment(1);
                tracing::warn!(
                    error = %error,
                    key = %key,
                    "cache read failed; falling back to source"
                );
            }
        }

        let value = load().await?;
        match serde_json::to_vec(&value) {
            Ok(payload) => {
                if let Err(error) = self.redis.set_bytes(&key, &payload, self.ttl_seconds).await {
                    tracing::warn!(error = %error, key = %key, "cache write failed");
                } else if let Some(index) = slot.index_key()
                    && let Err(error) = self
                        .redis
                        .set_add(&index, &key, self.ttl_seconds * INDEX_TTL_FACTOR)
                        .await
                {
                    tracing::warn!(error = %error, key = %index, "cache index update failed");
                }
            }
            Err(error) => {
                counter!("lingsense_cache_errors_total", "op" => "encode").increment(1);
                tracing::warn!(error = %error, key = %key, "failed to encode value for cache");
            }
        }
        Ok(value)
    }

    /// 精确失效；Redis 故障只记录日志，不影响已提交的业务写。
    pub async fn invalidate(&self, scopes: &[CacheScope]) {
        for scope in scopes {
            match scope {
                CacheScope::Navigation { workspace_id } => {
                    self.invalidate_navigation(*workspace_id).await;
                }
                CacheScope::DictItems { workspace_id, code } => {
                    let key = CacheSlot::DictItems {
                        workspace_id: *workspace_id,
                        code: code.clone(),
                    }
                    .key();
                    match self.redis.delete(&key).await {
                        Ok(()) => {
                            counter!("lingsense_cache_invalidations_total", "view" => "dict_items")
                                .increment(1);
                        }
                        Err(error) => {
                            tracing::warn!(error = %error, key = %key, "cache invalidation failed");
                        }
                    }
                }
            }
        }
    }

    /// 按工作区索引删除全部导航视图。
    async fn invalidate_navigation(&self, workspace_id: SnowflakeId) {
        let index = navigation_index_key(workspace_id);
        let mut keys = match self.redis.set_members(&index).await {
            Ok(keys) => keys,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    key = %index,
                    "failed to read navigation cache index"
                );
                return;
            }
        };
        if keys.is_empty() {
            return;
        }
        keys.push(index);
        match self.redis.delete_many(&keys).await {
            Ok(()) => {
                counter!("lingsense_cache_invalidations_total", "view" => "navigation")
                    .increment(1);
            }
            Err(error) => {
                tracing::warn!(error = %error, "failed to invalidate navigation cache");
            }
        }
    }
}

/// 导航缓存索引键：集合成员是该工作区已回填的导航数据键。
fn navigation_index_key(workspace_id: SnowflakeId) -> String {
    format!("{KEY_PREFIX}:{workspace_id}:nav:index")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> SnowflakeId {
        SnowflakeId::from_raw(42)
    }

    #[test]
    fn navigation_key_is_independent_of_role_order() {
        let first = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::Roles(vec![
                SnowflakeId::from_raw(7),
                SnowflakeId::from_raw(3),
                SnowflakeId::from_raw(7),
            ]),
        };
        let second = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::Roles(vec![
                SnowflakeId::from_raw(3),
                SnowflakeId::from_raw(7),
            ]),
        };
        assert_eq!(first.key(), second.key());
        assert_eq!(first.key(), "lingsense:cache:v1:42:nav:roles:3,7");
    }

    #[test]
    fn super_admin_and_role_audiences_use_distinct_keys() {
        let super_admin = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::SuperAdmin,
        };
        let roles = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::Roles(vec![SnowflakeId::from_raw(3)]),
        };
        assert_eq!(super_admin.key(), "lingsense:cache:v1:42:nav:all");
        assert_ne!(super_admin.key(), roles.key());
    }

    #[test]
    fn only_navigation_slots_use_an_index() {
        let navigation = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::SuperAdmin,
        };
        let dict = CacheSlot::DictItems {
            workspace_id: workspace(),
            code: "sys_user_status".to_owned(),
        };
        assert_eq!(
            navigation.index_key().as_deref(),
            Some("lingsense:cache:v1:42:nav:index")
        );
        assert_eq!(dict.index_key(), None);
        assert_eq!(dict.key(), "lingsense:cache:v1:42:dict:sys_user_status");
    }

    #[test]
    fn views_are_named_for_metrics() {
        let navigation = CacheSlot::Navigation {
            workspace_id: workspace(),
            audience: NavigationAudience::SuperAdmin,
        };
        let dict = CacheSlot::DictItems {
            workspace_id: workspace(),
            code: "code".to_owned(),
        };
        assert_eq!(navigation.view(), "navigation");
        assert_eq!(dict.view(), "dict_items");
    }
}
