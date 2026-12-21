//! WebSocket 升级的 Origin 校验。
//!
//! 带 `Origin` 的请求必须与请求 `Host` 同源，或命中 `realtime.allowed_origins`；
//! 缺失 `Origin` 的请求放行到票据校验（仍需有效票据）。

use url::Url;

/// 允许的 Origin 策略。
#[derive(Debug, Clone, Default)]
pub struct OriginPolicy {
    /// 归一化后的允许跨源（`scheme://host:port`）。
    allowed: Vec<String>,
}

impl OriginPolicy {
    /// 由配置项构造；非法配置项被忽略（服务启动校验会先拒绝，运行时只做安全降级）。
    pub fn new(entries: &[String]) -> Self {
        let allowed = entries
            .iter()
            .filter_map(|entry| normalize_origin(entry).ok())
            .collect();
        Self { allowed }
    }

    /// 请求的 Origin 是否允许：缺失放行，同源或命中白名单放行，其余拒绝。
    pub fn allows(&self, origin: Option<&str>, host: Option<&str>) -> bool {
        let Some(origin) = origin.map(str::trim).filter(|value| !value.is_empty()) else {
            return true;
        };
        let Ok(parsed) = parse_origin(origin) else {
            return false;
        };
        let normalized = canonical_origin(&parsed);
        if self.allowed.iter().any(|entry| entry == &normalized) {
            return true;
        }
        host.is_some_and(|host| same_origin(&parsed, host))
    }
}

/// 校验配置中的 Origin 条目是否合法（供启动校验使用）。
pub fn validate_allowed_origins(entries: &[String]) -> Result<(), String> {
    for entry in entries {
        normalize_origin(entry).map_err(|error| format!("{entry:?}: {error}"))?;
    }
    Ok(())
}

/// 解析 Origin 或配置条目；拒绝带路径、查询串、片段或凭据的输入。
fn parse_origin(value: &str) -> Result<Url, &'static str> {
    let url = Url::parse(value.trim()).map_err(|_| "invalid origin URL")?;
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
        return Err("origin scheme must be http, https, ws or wss");
    }
    if url.host_str().is_none() {
        return Err("origin must contain a host");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("origin must not contain credentials");
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err("origin must not contain path, query or fragment");
    }
    Ok(url)
}

/// 归一化为 `scheme://host:port`（端口取已知默认值）。
fn normalize_origin(value: &str) -> Result<String, &'static str> {
    parse_origin(value).map(|url| canonical_origin(&url))
}

/// Origin 的规范字符串表示；主机名与协议一律小写。
fn canonical_origin(url: &Url) -> String {
    let scheme = url.scheme();
    let host = unbracket_host(url.host_str().unwrap_or_default());
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    let port = url.port_or_known_default().unwrap_or_default();
    format!("{scheme}://{host}:{port}")
}

/// 去掉 IPv6 主机两端的方括号并转小写。
fn unbracket_host(host: &str) -> String {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    host.to_ascii_lowercase()
}

/// Origin 是否与请求 Host 同源。
fn same_origin(origin: &Url, host: &str) -> bool {
    let Some((host_name, host_port)) = split_host(host) else {
        return false;
    };
    let Some(origin_host) = origin.host_str() else {
        return false;
    };
    if unbracket_host(origin_host) != host_name {
        return false;
    }
    match host_port {
        Some(port) => origin.port_or_known_default() == Some(port),
        // Host 头未显式带端口时，仅接受 Origin 使用该协议的默认端口。
        None => origin.port_or_known_default() == default_port(origin.scheme()),
    }
}

/// 拆分 Host 头（支持 `[::1]:8088` 形式）为主机名与可选端口。
fn split_host(host: &str) -> Option<(String, Option<u16>)> {
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    if let Some(rest) = host.strip_prefix('[') {
        let (address, tail) = rest.split_once(']')?;
        if address.is_empty() {
            return None;
        }
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?.parse::<u16>().ok()?)
        };
        return Some((address.to_ascii_lowercase(), port));
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') => {
            Some((name.to_ascii_lowercase(), Some(port.parse::<u16>().ok()?)))
        }
        _ => Some((host.to_ascii_lowercase(), None)),
    }
}

/// 协议默认端口。
fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_missing_origin() {
        let policy = OriginPolicy::default();
        assert!(policy.allows(None, Some("localhost:8088")));
        assert!(policy.allows(Some("   "), Some("localhost:8088")));
    }

    #[test]
    fn accepts_same_origin_host_and_port() {
        let policy = OriginPolicy::default();
        let cases = [
            ("http://localhost:8088", "localhost:8088", true),
            ("http://LOCALHOST:8088", "localhost:8088", true),
            ("https://example.com", "example.com", true),
            ("https://example.com:443", "example.com", true),
            ("http://example.com", "example.com:8088", false),
            ("http://example.com:8088", "example.com", false),
            ("http://localhost:8088", "localhost:5173", false),
            ("http://evil.example", "localhost:8088", false),
            ("http://[::1]:8088", "[::1]:8088", true),
            ("http://[::1]:8088", "[::1]:5173", false),
            ("null", "localhost:8088", false),
            ("http://localhost:8088/path", "localhost:8088", false),
            ("http://user:pass@localhost:8088", "localhost:8088", false),
            ("ftp://localhost:8088", "localhost:8088", false),
        ];
        for (origin, host, expected) in cases {
            assert_eq!(
                policy.allows(Some(origin), Some(host)),
                expected,
                "用例：origin={origin} host={host}"
            );
        }
        assert!(!policy.allows(Some("http://localhost:8088"), None));
    }

    #[test]
    fn allows_configured_cross_origins() {
        let policy = OriginPolicy::new(&[
            "https://admin.example.com".to_owned(),
            "http://localhost:5173/".to_owned(),
        ]);
        assert!(policy.allows(Some("https://admin.example.com"), Some("api.example.com")));
        assert!(policy.allows(
            Some("https://admin.example.com:443"),
            Some("api.example.com")
        ));
        assert!(policy.allows(Some("http://localhost:5173"), Some("localhost:8088")));
        assert!(!policy.allows(Some("http://localhost:5174"), Some("localhost:8088")));
        assert!(!policy.allows(
            Some("https://admin.example.com.evil.com"),
            Some("api.example.com")
        ));
    }

    #[test]
    fn validates_configured_origins() {
        for valid in [
            "https://admin.example.com",
            "http://localhost:5173",
            "http://127.0.0.1:8080",
            "https://[::1]:8443",
        ] {
            assert!(
                validate_allowed_origins(&[valid.to_owned()]).is_ok(),
                "合法 Origin：{valid}"
            );
        }
        for invalid in [
            "",
            "admin.example.com",
            "ftp://admin.example.com",
            "https://admin.example.com/path",
            "https://admin.example.com?x=1",
            "https://user:pass@admin.example.com",
            "null",
        ] {
            assert!(
                validate_allowed_origins(&[invalid.to_owned()]).is_err(),
                "非法 Origin：{invalid}"
            );
        }
        assert!(validate_allowed_origins(&[]).is_ok());
    }
}
