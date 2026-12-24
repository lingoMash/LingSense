//! 出站 HTTP 客户端统一构造：连接级代理与默认直连策略的唯一入口。
//!
//! 所有到供应商的请求（对话、嵌入、语音转写、文档解析、探活）都通过本模块构造客户端：
//! 配置了代理时走 `reqwest::Proxy`；未配置代理时显式调用 `.no_proxy()`，屏蔽系统环境变量
//! 代理（rustls 特性会带入 reqwest 的 `system-proxy`），保证「默认无需代理」。
//! 对话流式调用不设总超时（沿用 `stream.rs` 的分片超时语义），其余调用使用传入的总超时。

use std::time::Duration;

use reqwest::Proxy;
use rig_core::http_client::DynHttpClient;
use rig_reqwest::ReqwestClient;

use crate::error::LlmError;

/// 代理地址最大字符数。
const MAX_PROXY_URL_CHARS: usize = 512;

/// 校验并归一化代理地址：空串或纯空白表示直连，返回 `None`；否则返回去空白后的地址。
pub fn normalize_proxy_url(value: &str) -> Result<Option<String>, LlmError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let invalid = || LlmError::Configuration("model.proxy_url is invalid".to_owned());
    if trimmed.chars().count() > MAX_PROXY_URL_CHARS
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(invalid());
    }
    let url = url::Url::parse(trimmed).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err(invalid());
    }
    if url.host_str().is_none_or(str::is_empty)
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return Err(invalid());
    }
    let has_username = !url.username().is_empty();
    let has_password = url.password().is_some();
    if has_username != has_password {
        return Err(invalid());
    }
    Ok(Some(trimmed.to_owned()))
}

/// 构造出站 HTTP 客户端：有代理走代理，无代理显式关闭系统代理（默认无需代理）。
pub(crate) fn build_http_client(
    proxy_url: Option<&str>,
    timeout: Option<Duration>,
) -> Result<reqwest::Client, LlmError> {
    let proxy = proxy_url.map(normalize_proxy_url).transpose()?.flatten();
    let mut builder = reqwest::Client::builder();
    builder = match proxy {
        Some(url) => {
            let proxy = Proxy::all(&url)
                .map_err(|_| LlmError::Configuration("model.proxy_url is invalid".to_owned()))?;
            builder.proxy(proxy)
        }
        None => builder.no_proxy(),
    };
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    builder
        .build()
        .map_err(|error| LlmError::Configuration(format!("failed to build HTTP client: {error}")))
}

/// 构造对话适配器使用的 rig 传输：包装带代理配置的 reqwest 客户端，不设总超时。
pub(crate) fn chat_transport(proxy_url: Option<&str>) -> Result<DynHttpClient, LlmError> {
    let client = build_http_client(proxy_url, None)?;
    Ok(DynHttpClient::new(ReqwestClient::from(client)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_rejects_proxy_urls() {
        for valid in [
            "http://127.0.0.1:7890",
            " https://proxy.example.com:8443 ",
            "socks5://127.0.0.1:1080",
            "socks5h://user:pass@proxy.example.com:1080",
            "http://user:p%40ss@proxy.example.com:8080",
        ] {
            let normalized = normalize_proxy_url(valid).expect("合法代理地址");
            assert_eq!(normalized.as_deref(), Some(valid.trim()), "用例：{valid}");
        }
        assert_eq!(normalize_proxy_url("   ").expect("空白表示直连"), None);
        assert_eq!(normalize_proxy_url("").expect("空串表示直连"), None);
        for bad in [
            "127.0.0.1:7890",
            "ftp://127.0.0.1:21",
            "http://",
            "http://ho st:7890",
            "http://127.0.0.1:7890/path",
            "http://127.0.0.1:7890?x=1",
            "http://user@127.0.0.1:7890",
            "http://:pass@127.0.0.1:7890",
            &format!("http://127.0.0.1:7890/{}", "a".repeat(MAX_PROXY_URL_CHARS)),
        ] {
            let error = normalize_proxy_url(bad).expect_err("非法代理地址应拒绝");
            assert!(matches!(error, LlmError::Configuration(_)), "用例：{bad}");
        }
    }

    #[test]
    fn builds_clients_with_and_without_proxy() {
        let proxies = [
            None,
            Some("http://127.0.0.1:7890"),
            Some("socks5://127.0.0.1:1080"),
        ];
        for proxy in proxies {
            build_http_client(proxy, Some(Duration::from_secs(1)))
                .unwrap_or_else(|error| panic!("代理 {proxy:?} 构造失败: {error}"));
            chat_transport(proxy)
                .unwrap_or_else(|error| panic!("代理 {proxy:?} 构造失败: {error}"));
        }
        assert!(
            build_http_client(Some("ftp://127.0.0.1:21"), None).is_err(),
            "非法代理应拒绝"
        );
    }
}
