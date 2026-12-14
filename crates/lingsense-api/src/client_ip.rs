//! 客户端 IP 解析：只信任来自可信代理的转发头。
//!
//! `X-Forwarded-For` 由客户端完全可控，直接采信会让登录失败限流与登录日志同时失真。
//! 这里的规则是：只有 TCP 对端地址落在 `server.trusted_proxies` 内时才解析转发链，
//! 并从右向左跳过可信跳、取第一个不可信地址；对端不可信时一律使用对端地址。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use axum::http::HeaderMap;

/// 标准转发链头名称。
const FORWARDED_FOR: &str = "x-forwarded-for";
/// 单跳地址头名称；仅在转发链为空时作为兜底。
const REAL_IP: &str = "x-real-ip";

/// 可信反向代理集合：支持单个地址与 CIDR 网段。
#[derive(Debug, Clone, Default)]
pub struct TrustedProxies {
    /// 已解析的网段条目。
    entries: Vec<ProxyNet>,
}

impl TrustedProxies {
    /// 由配置条目构造；单条非法即整体失败，避免带着残缺的可信名单启动。
    pub fn new<I, S>(entries: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut parsed = Vec::new();
        for raw in entries {
            let entry = raw.as_ref().trim();
            if entry.is_empty() {
                continue;
            }
            parsed.push(ProxyNet::parse(entry)?);
        }
        Ok(Self { entries: parsed })
    }

    /// 是否没有任何条目；为空时所有转发头一律忽略。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 条目数量。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 地址是否落在任一可信网段内。
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = normalize(ip);
        self.entries.iter().any(|entry| entry.contains(ip))
    }
}

/// 解析客户端 IP：对端不可信时忽略转发头。
pub fn resolve_client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &TrustedProxies) -> IpAddr {
    let peer = normalize(peer);
    if !trusted.contains(peer) {
        return peer;
    }
    let chain = forwarded_chain(headers);
    for hop in chain.iter().rev() {
        if !trusted.contains(*hop) {
            return *hop;
        }
    }
    if chain.is_empty()
        && let Some(ip) = single_header_ip(headers, REAL_IP)
    {
        return ip;
    }
    peer
}

/// 把 IPv4 映射的 IPv6 地址归一为 IPv4，避免双栈监听下网段匹配失效。
fn normalize(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        IpAddr::V4(_) => ip,
    }
}

/// 按出现顺序读取转发链：最左侧是原始客户端，最右侧是最近的代理。
fn forwarded_chain(headers: &HeaderMap) -> Vec<IpAddr> {
    let mut chain = Vec::new();
    for value in headers.get_all(FORWARDED_FOR) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        chain.extend(text.split(',').filter_map(|hop| parse_ip(hop.trim())));
    }
    chain
}

/// 读取单值地址头。
fn single_header_ip(headers: &HeaderMap, name: &str) -> Option<IpAddr> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| parse_ip(value.trim()))
}

/// 解析单跳地址；容忍 `1.2.3.4:5678` 与 `[::1]:5678` 这类带端口的书写。
fn parse_ip(raw: &str) -> Option<IpAddr> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(normalize(ip));
    }
    if let Some(rest) = raw.strip_prefix('[')
        && let Some((host, _)) = rest.split_once(']')
        && let Ok(ip) = host.parse::<Ipv6Addr>()
    {
        return Some(IpAddr::V6(ip));
    }
    if let Some((host, port)) = raw.rsplit_once(':')
        && !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && let Ok(ip) = host.parse::<Ipv4Addr>()
    {
        return Some(IpAddr::V4(ip));
    }
    None
}

/// 单条可信网段。
#[derive(Debug, Clone, Copy)]
enum ProxyNet {
    /// 单个地址。
    Exact(IpAddr),
    /// IPv4 网段。
    V4 { network: u32, mask: u32 },
    /// IPv6 网段。
    V6 { network: u128, mask: u128 },
}

impl ProxyNet {
    /// 解析 `ip` 或 `ip/前缀长度`。
    fn parse(entry: &str) -> Result<Self, String> {
        let Some((address, bits)) = entry.split_once('/') else {
            return address_of(entry).map(Self::Exact);
        };
        let address = address_of(address)?;
        let bits: u32 = bits
            .parse()
            .map_err(|_| format!("invalid prefix length in trusted proxy `{entry}`"))?;
        match address {
            IpAddr::V4(v4) => {
                if bits > 32 {
                    return Err(format!("IPv4 prefix length out of range in `{entry}`"));
                }
                let mask = mask_v4(bits);
                Ok(Self::V4 {
                    network: u32::from(v4) & mask,
                    mask,
                })
            }
            IpAddr::V6(v6) => {
                if bits > 128 {
                    return Err(format!("IPv6 prefix length out of range in `{entry}`"));
                }
                let mask = mask_v6(bits);
                Ok(Self::V6 {
                    network: u128::from(v6) & mask,
                    mask,
                })
            }
        }
    }

    /// 地址是否落在该网段内。
    fn contains(self, ip: IpAddr) -> bool {
        match (self, ip) {
            (Self::Exact(expected), actual) => expected == actual,
            (Self::V4 { network, mask }, IpAddr::V4(v4)) => u32::from(v4) & mask == network,
            (Self::V6 { network, mask }, IpAddr::V6(v6)) => u128::from(v6) & mask == network,
            _ => false,
        }
    }
}

/// 解析单个地址字面量。
fn address_of(raw: &str) -> Result<IpAddr, String> {
    raw.parse()
        .map_err(|_| format!("invalid address in trusted proxy `{raw}`"))
}

/// 由前缀长度生成 IPv4 掩码。
const fn mask_v4(bits: u32) -> u32 {
    if bits == 0 {
        0
    } else {
        u32::MAX << (32 - bits)
    }
}

/// 由前缀长度生成 IPv6 掩码。
const fn mask_v6(bits: u32) -> u128 {
    if bits == 0 {
        0
    } else {
        u128::MAX << (128 - bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    /// 构造带多条转发头的请求头集合。
    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(FORWARDED_FOR, HeaderValue::from_str(value).expect("header"));
        }
        headers
    }

    fn trusted(entries: &[&str]) -> TrustedProxies {
        TrustedProxies::new(entries.iter().copied()).expect("valid trusted proxies")
    }

    fn ip(value: &str) -> IpAddr {
        value.parse().expect("valid ip")
    }

    #[test]
    fn parses_exact_address_and_cidr() {
        let proxies = trusted(&["10.0.0.1", "192.168.0.0/16", "2001:db8::/32", "::1"]);

        assert_eq!(proxies.len(), 4);
        assert!(proxies.contains(ip("10.0.0.1")));
        assert!(!proxies.contains(ip("10.0.0.2")));
        assert!(proxies.contains(ip("192.168.31.7")));
        assert!(!proxies.contains(ip("192.169.0.1")));
        assert!(proxies.contains(ip("2001:db8:1::5")));
        assert!(!proxies.contains(ip("2001:db9::1")));
        assert!(proxies.contains(ip("::1")));
    }

    #[test]
    fn rejects_invalid_entries() {
        for entry in ["not-an-ip", "10.0.0.0/33", "2001:db8::/129", "10.0.0.1/x"] {
            assert!(
                TrustedProxies::new([entry]).is_err(),
                "应拒绝非法条目：{entry}"
            );
        }
    }

    #[test]
    fn blank_entries_are_dropped() {
        let proxies = trusted(&["  ", ""]);

        assert!(proxies.is_empty());
        assert_eq!(proxies.len(), 0);
    }

    #[test]
    fn untrusted_peer_ignores_forwarded_headers() {
        let proxies = trusted(&["10.0.0.0/8"]);
        let headers = headers(&["1.2.3.4"]);

        // 对端是公网地址：转发头完全不可信，直接取对端。
        let resolved = resolve_client_ip(ip("203.0.113.9"), &headers, &proxies);

        assert_eq!(resolved, ip("203.0.113.9"));
    }

    #[test]
    fn empty_trusted_list_ignores_forwarded_headers() {
        let proxies = TrustedProxies::default();
        let headers = headers(&["1.2.3.4"]);

        let resolved = resolve_client_ip(ip("203.0.113.9"), &headers, &proxies);

        assert_eq!(resolved, ip("203.0.113.9"));
    }

    #[test]
    fn trusted_peer_takes_rightmost_untrusted_hop() {
        let proxies = trusted(&["10.0.0.1", "192.168.0.0/16"]);
        // 客户端伪造了最左值，真实客户端是链尾前的 198.51.100.7。
        let headers = headers(&["1.1.1.1, 198.51.100.7, 192.168.5.5"]);

        let resolved = resolve_client_ip(ip("10.0.0.1"), &headers, &proxies);

        assert_eq!(resolved, ip("198.51.100.7"));
    }

    #[test]
    fn trusted_peer_skips_all_trusted_hops() {
        let proxies = trusted(&["10.0.0.0/8"]);
        let headers = headers(&["10.9.9.9"]);

        // 整条链都可信时没有可归因的客户端地址，退回对端。
        let resolved = resolve_client_ip(ip("10.0.0.1"), &headers, &proxies);

        assert_eq!(resolved, ip("10.0.0.1"));
    }

    #[test]
    fn trusted_peer_without_forwarded_headers_uses_real_ip() {
        let proxies = trusted(&["10.0.0.1"]);
        let mut headers = HeaderMap::new();
        headers.insert(REAL_IP, HeaderValue::from_static("198.51.100.7"));

        let resolved = resolve_client_ip(ip("10.0.0.1"), &headers, &proxies);

        assert_eq!(resolved, ip("198.51.100.7"));
    }

    #[test]
    fn malformed_forwarded_entries_are_skipped() {
        let proxies = trusted(&["10.0.0.1"]);
        let headers = headers(&["unknown, 198.51.100.7:443"]);

        let resolved = resolve_client_ip(ip("10.0.0.1"), &headers, &proxies);

        assert_eq!(resolved, ip("198.51.100.7"));
    }

    #[test]
    fn ipv4_mapped_peer_matches_ipv4_network() {
        let proxies = trusted(&["10.0.0.0/8"]);

        assert!(proxies.contains(ip("::ffff:10.1.2.3")));
    }
}
