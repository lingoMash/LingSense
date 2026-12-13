//! 列表查询公共参数：分页归一化 + 任意条件键值对。

use std::collections::BTreeMap;
use std::fmt;

use axum::extract::{FromRequestParts, Query};
use axum::http::header::ACCEPT_LANGUAGE;
use axum::http::request::Parts;
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::page::PageParams;
use serde::de::{self, DeserializeOwned, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::request_id::RequestId;

/// 通用分页响应。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PageResponse<T> {
    /// 当前页数据。
    pub items: Vec<T>,
    /// 总条数。
    pub total: i64,
    /// 当前页。
    pub page: i64,
    /// 每页数量。
    pub page_size: i64,
}

impl<T> PageResponse<T> {
    /// 以归一化分页参数构造，保证响应页码与请求口径一致。
    pub fn new(items: Vec<T>, total: i64, page: PageParams) -> Self {
        Self {
            items,
            total,
            page: page.page(),
            page_size: page.page_size(),
        }
    }
}

/// 列表查询基础参数：`page` / `pageSize` 分页，其余参数统一进入条件键值对。
///
/// 条件键与接口字段同名（如 `keyword`、`status`、`deptId`），按需读取；
/// 未识别的键保持原样，供后续扩展条件而无需修改基础结构。
#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    page: Option<i64>,
    page_size: Option<i64>,
    filters: BTreeMap<String, String>,
}

impl ListQuery {
    /// 归一化分页参数。
    pub fn page_params(&self) -> PageParams {
        PageParams::new(self.page, self.page_size)
    }

    /// 读取条件值：去首尾空白，空串视为未传。
    pub fn filter(&self, key: &str) -> Option<&str> {
        self.filters
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    /// 读取雪花 ID 条件；非法值返回 `400 invalid_arguments`。
    pub fn snowflake_filter(
        &self,
        request_id: &RequestId,
        locale: Locale,
        key: &str,
    ) -> Result<Option<SnowflakeId>, ApiError> {
        match self.filter(key) {
            Some(value) => value.parse().map(Some).map_err(|_| {
                ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
                    .with_details(json!({ "field": key }))
            }),
            None => Ok(None),
        }
    }

    /// 全部条件键值对。
    pub fn filters(&self) -> &BTreeMap<String, String> {
        &self.filters
    }
}

impl<'de> Deserialize<'de> for ListQuery {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ListQueryVisitor;

        impl<'de> Visitor<'de> for ListQueryVisitor {
            type Value = ListQuery;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("list query parameters")
            }

            fn visit_map<A>(self, mut map: A) -> Result<ListQuery, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut query = ListQuery::default();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    match key.as_str() {
                        "page" => query.page = Some(parse_number(&key, &value)?),
                        "pageSize" => query.page_size = Some(parse_number(&key, &value)?),
                        _ => {
                            query.filters.insert(key, value);
                        }
                    }
                }
                Ok(query)
            }
        }

        deserializer.deserialize_map(ListQueryVisitor)
    }
}

fn parse_number<E: de::Error>(key: &str, value: &str) -> Result<i64, E> {
    value
        .parse()
        .map_err(|_| E::custom(format!("{key} must be an integer")))
}

/// 统一查询参数提取器：解析失败时返回 `invalid_arguments` 信封。
pub struct ApiQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let request_id = parts
            .extensions
            .get::<RequestId>()
            .cloned()
            .unwrap_or_else(|| RequestId("unknown".to_owned()));
        let locale = Locale::from_accept_language(
            parts
                .headers
                .get(ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok()),
        );
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => {
                tracing::debug!(detail = %rejection.body_text(), "query parameters rejected");
                Err(
                    ApiError::new(&request_id, ErrorCode::InvalidArguments, locale)
                        .with_details(json!({ "reason": "invalid_query" })),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_pagination_and_keeps_filters() {
        let query: ListQuery = serde_json::from_str(
            r#"{"page":"0","pageSize":"500","keyword":"  用户  ","status":"","deptId":"4190209"}"#,
        )
        .expect("parse query");
        let page = query.page_params();
        assert_eq!((page.page(), page.page_size()), (1, 100));
        assert_eq!(query.filter("keyword"), Some("用户"));
        assert_eq!(query.filter("status"), None);
        assert_eq!(query.filter("deptId"), Some("4190209"));
    }

    #[test]
    fn rejects_non_numeric_pagination() {
        assert!(serde_json::from_str::<ListQuery>(r#"{"page":"abc"}"#).is_err());
        assert!(serde_json::from_str::<ListQuery>(r#"{"pageSize":"-1.5"}"#).is_err());
    }
}
