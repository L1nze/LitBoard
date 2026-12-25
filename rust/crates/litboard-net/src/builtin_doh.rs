//! 内置白名单域名的加密 DNS（DoH）兜底解析，仅返回已校验的公网 IP。
#![forbid(unsafe_code)]

use crate::is_public_ip;
use serde_json::Value;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

const MAX_DOH_BYTES: u64 = 32 * 1024;
const ALIDNS_IPS: [[u8; 4]; 2] = [[223, 5, 5, 5], [223, 6, 6, 6]];

/// 依次通过公网 DoH 端点解析目标域名的公网 IPv4 地址。
pub(super) fn resolve_public_ips(host: &str) -> Vec<SocketAddr> {
    let ali_url = format!("https://dns.alidns.com/resolve?name={host}&type=A");
    let ali_addrs: Vec<_> = ALIDNS_IPS.iter().map(|ip| SocketAddr::from((*ip, 443))).collect();
    let cf1 = format!("https://1.1.1.1/dns-query?name={host}&type=A");
    let cf2 = format!("https://1.0.0.1/dns-query?name={host}&type=A");
    for (url, pinned) in [(&ali_url, Some(ali_addrs)), (&cf1, None), (&cf2, None)] {
        if let Some(ips) = query_endpoint(url, pinned) {
            return ips;
        }
    }
    Vec::new()
}

/// 请求单个 DoH JSON 端点并过滤出公网套接字地址。
fn query_endpoint(url: &str, pinned: Option<Vec<SocketAddr>>) -> Option<Vec<SocketAddr>> {
    let mut builder = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(3))
        .timeout(Duration::from_secs(4))
        .user_agent(concat!("LitBoard/", env!("CARGO_PKG_VERSION")));
    if let Some(addrs) = pinned {
        builder = builder.resolver(move |_: &str| Ok(addrs.clone()));
    }
    let resp = builder.build().get(url).set("Accept", "application/dns-json").call().ok()?;
    if resp.status() != 200 { return None; }
    let mut body = String::new();
    resp.into_reader().take(MAX_DOH_BYTES + 1).read_to_string(&mut body).ok()?;
    if body.len() as u64 > MAX_DOH_BYTES { return None; }
    let ips = parse_doh_answers(&body);
    (!ips.is_empty()).then_some(ips)
}

/// 解析 DoH JSON 应答，仅保留 A/AAAA 中的去重公网地址。
pub(super) fn parse_doh_answers(body: &str) -> Vec<SocketAddr> {
    let Ok(val) = serde_json::from_str::<Value>(body) else { return Vec::new(); };
    let Some(answers) = val.get("Answer").and_then(Value::as_array) else { return Vec::new(); };
    let mut out = Vec::new();
    for item in answers {
        let kind = item.get("type").and_then(Value::as_u64);
        if !matches!(kind, Some(1 | 28)) { continue; }
        let Some(ip) = item.get("data").and_then(Value::as_str).and_then(|s| s.parse::<IpAddr>().ok()) else { continue; };
        let sock = SocketAddr::new(ip, 443);
        if is_public_ip(ip) && !out.contains(&sock) { out.push(sock); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 校验 DoH 解析只保留公网 A/AAAA 记录并剔除内网与 CNAME。
    #[test]
    fn doh_parser_keeps_only_public_ips() {
        let json = r#"{"Status":0,"Answer":[
            {"type":5,"data":"github.edge.example."},
            {"type":1,"data":"127.0.0.1"},
            {"type":1,"data":"198.18.0.1"},
            {"type":1,"data":"20.205.243.168"},
            {"type":1,"data":"20.205.243.168"},
            {"type":28,"data":"fc00::1"},
            {"type":28,"data":"2606:50c0:8000::153"}
        ]}"#;
        let parsed = parse_doh_answers(json);
        assert_eq!(parsed, vec![
            SocketAddr::from(([20, 205, 243, 168], 443)),
            "2606:50c0:8000::153".parse::<IpAddr>().map(|ip| SocketAddr::new(ip, 443)).unwrap(),
        ]);
        assert!(parse_doh_answers("not-json").is_empty());
    }
}
