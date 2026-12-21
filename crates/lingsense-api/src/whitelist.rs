//! 免登录 URL 白名单与鉴权闸门。
//!
//! 白名单条目是请求路径模式（如 `/api/v1/auth/login`、`/api/v1/public/*`），
//! `*` 匹配任意字符序列，可配置多条；匹配只看路径，与主机、协议、查询串无关。
//! 命中白名单的请求不参与登录态校验，其余请求必须携带有效 Bearer 令牌，
//! 认证结果注入请求扩展供提取器复用。实时升级路径 `/api/v1/ws` 始终由网关自行验票，
//! 不受白名单配置增删影响。

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::ACCEPT_LANGUAGE;
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use lingsense_auth::{AuthService, Credential};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;

use crate::auth::auth_error;
use crate::error::ApiError;
use crate::request_id::RequestId;

/// 运维端点：健康检查、指标与接口文档不参与业务鉴权闸门。
const INFRA_PATHS: [&str; 4] = ["/healthz", "/readyz", "/metrics", "/api-docs/openapi.json"];

/// 免登录 URL 白名单。
#[derive(Debug, Clone, Default)]
pub struct UrlWhitelist {
    /// 已规范化的路径模式：去首尾空白、丢弃空串。
    patterns: Vec<String>,
}

impl UrlWhitelist {
    /// 由配置中的路径模式构造。
    pub fn new<I, S>(patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let patterns = patterns
            .into_iter()
            .map(|pattern| pattern.as_ref().trim().to_owned())
            .filter(|pattern| !pattern.is_empty())
            .collect();
        Self { patterns }
    }

    /// 是否没有任何条目；为空时全部业务接口都要求登录。
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// 条目数量。
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    /// 请求路径是否命中白名单。
    pub fn allows(&self, path: &str) -> bool {
        self.patterns
            .iter()
            .any(|pattern| glob_match(pattern, path))
    }
}

/// 鉴权闸门状态。
#[derive(Clone)]
pub struct Gate {
    /// 免登录 URL 白名单。
    whitelist: Arc<UrlWhitelist>,
    /// 认证服务。
    auth: Arc<dyn AuthService>,
}

impl Gate {
    /// 由白名单与认证服务构造。
    pub fn new(whitelist: Arc<UrlWhitelist>, auth: Arc<dyn AuthService>) -> Self {
        Self { whitelist, auth }
    }
}

/// 中间件入口：命中白名单直接放行，其余请求必须携带有效令牌。
pub async fn layer(State(gate): State<Gate>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    // 实时升级路径自行校验一次性票据，不受可配置免检白名单影响。
    if is_infra_path(path) || crate::realtime::is_upgrade_path(path) {
        return next.run(request).await;
    }

    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(|| RequestId("unknown".to_owned()));
    let locale = Locale::from_accept_language(
        request
            .headers()
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    );

    if gate.whitelist.allows(path) {
        return next.run(request).await;
    }

    let token = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let Some(token) = token else {
        return ApiError::new(&request_id, ErrorCode::Unauthorized, locale).into_response();
    };

    match gate.auth.authenticate(Credential::Bearer(&token)).await {
        Ok(principal) => {
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(error) => auth_error(&request_id, locale, error).into_response(),
    }
}

/// 是否运维端点。
fn is_infra_path(path: &str) -> bool {
    INFRA_PATHS.contains(&path)
}

/// 通配符匹配：`*` 匹配任意字符序列（含 `/`），其余字符逐字比较。
pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut p, mut t) = (0, 0);
    // 最近一次 `*` 的位置与它当前吞到的文本位置，用于失配回溯。
    let mut star: Option<usize> = None;
    let mut mark = 0;

    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(index) = star {
            p = index + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }

    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whitelist(patterns: &[&str]) -> UrlWhitelist {
        UrlWhitelist::new(patterns.iter().copied())
    }

    #[test]
    fn matches_path_exactly() {
        let whitelist = whitelist(&["/api/v1/auth/login"]);

        assert!(whitelist.allows("/api/v1/auth/login"));
        assert!(!whitelist.allows("/api/v1/auth/login/extra"));
        assert!(!whitelist.allows("/api/v1/auth/logout"));
    }

    #[test]
    fn wildcard_matches_any_character_sequence() {
        let whitelist = whitelist(&["/api/v1/public/*"]);

        assert!(whitelist.allows("/api/v1/public/report"));
        assert!(whitelist.allows("/api/v1/public/a/b"));
        assert!(!whitelist.allows("/api/v1/private/report"));
    }

    #[test]
    fn supports_multiple_entries() {
        let whitelist = whitelist(&["/order/*", "/biz/*"]);

        assert_eq!(whitelist.len(), 2);
        assert!(whitelist.allows("/order/list"));
        assert!(whitelist.allows("/biz/detail/1"));
        assert!(!whitelist.allows("/api/v1/auth/login"));
    }

    #[test]
    fn blank_entries_are_dropped() {
        let whitelist = whitelist(&["  ", ""]);

        assert!(whitelist.is_empty());
        assert_eq!(whitelist.len(), 0);
    }

    #[test]
    fn matching_ignores_host_and_query() {
        let whitelist = whitelist(&["/order/*"]);

        // 只比较路径：调用方传入的已经是 request path，不含主机与查询串。
        assert!(whitelist.allows("/order/list"));
        assert!(!whitelist.allows("/api/v1/order/list"));
    }

    #[test]
    fn path_matching_is_case_sensitive() {
        let whitelist = whitelist(&["/Order/*"]);

        assert!(whitelist.allows("/Order/list"));
        assert!(!whitelist.allows("/order/list"));
    }

    #[test]
    fn empty_whitelist_allows_nothing() {
        let empty = UrlWhitelist::default();

        assert!(empty.is_empty());
        assert!(!empty.allows("/api/v1/auth/login"));
    }
}
