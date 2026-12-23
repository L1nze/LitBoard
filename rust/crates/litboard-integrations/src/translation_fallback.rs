//! 免费翻译依次尝试各服务，错误摘要不回显带原文的请求地址。
#![forbid(unsafe_code)]

/// 免费服务失败时尝试其他可用服务。
pub fn with_fallback<T>(active: &str, free: bool,
    mut call: impl FnMut(&str) -> Result<T, String>) -> Result<(T, String), String> {
    let others = ["google", "mymemory", "volc", "tencent", "cnki"];
    let free = free && others.contains(&active);
    let mut failures = Vec::new();
    for name in std::iter::once(active).chain(others.into_iter().filter(|id| *id != active)) {
        match call(name) {
            Ok(value) => return Ok((value, name.into())),
            Err(err) => {
                // 首选服务的输入上限生效，备选服务上限较低时继续尝试。
                if name == active && err.starts_with("无效输入：") { return Err(err); }
                failures.push(format!("{name} 失败：{}", summary(&err)));
                if !free { break; }
            }
        }
    }
    Err(failures.join("；"))
}

/// 删去请求地址并限制每项长度。
fn summary(message: &str) -> String {
    let msg = message.trim().trim_start_matches("HTTP 请求失败：");
    let mut words = msg.split_whitespace().filter(|s| !s.contains("://")).peekable();
    if words.peek().is_none() { return "连接失败".into(); }
    let text = words.collect::<Vec<_>>().join(" ");
    let mut iter = text.chars();
    let mut short: String = iter.by_ref().take(48).collect();
    if iter.next().is_some() { short.push('…'); }
    short
}

/// 验证传输、限流及解析失败逐个切换。
#[test]
fn all_free_failures_advance() {
    let errors = ["HTTP 请求失败：https://translate.volcengine.com/crx?q=secret: Connection Failed",
        "HTTP 403", "HTTP 429", "EOF", "解码失败：JSON"];
    for error in errors {
        let mut visited = Vec::new();
        let result = with_fallback::<()>("volc", true, |name| {
            visited.push(name.to_owned());
            Err(error.into())
        }).unwrap_err();
        assert_eq!(visited, ["volc", "google", "mymemory", "tencent", "cnki"]);
        assert!(!result.contains("secret") && !result.contains("://"));
    }
    let mut calls = 0;
    let err = with_fallback::<()>("volc", true, |_| {
        calls += 1;
        Err("无效输入：单次翻译不能超过 10000 个字符".into())
    }).unwrap_err();
    assert!(err.contains("10000"));
    assert_eq!(calls, 1);
}
