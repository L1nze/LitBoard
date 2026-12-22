//! 为本地文本查找编译内容模式和路径通配符。

use regex::{Regex, RegexBuilder};

/// 有大小限制的本地文件检索模式。
pub struct FilePattern(Regex);

impl FilePattern {
    /// 编译逐行正则或字面内容模式。
    pub fn content(pattern: &str, literal: bool, ignore_case: bool) -> Result<Self, String> {
        let pattern = if literal { regex::escape(pattern) } else { pattern.to_owned() };
        Self::compile(&pattern, ignore_case)
    }

    /// 编译支持递归与扩展名枚举的通配符。
    pub fn glob(pattern: &str, ignore_case: bool) -> Result<Self, String> {
        let mut chars = pattern.chars().peekable();
        let mut regex = String::from(r"\A");
        let mut brace = false;
        while let Some(c) = chars.next() {
            match c {
                '*' if chars.next_if_eq(&'*').is_some() => {
                    regex.push_str(if chars.next_if_eq(&'/').is_some() { "(?:.*/)?" } else { ".*" });
                }
                '*' => regex.push_str("[^/]*"),
                '?' => regex.push_str("[^/]"),
                '[' => regex.push_str(&glob_class(&mut chars)?),
                '{' if !brace => { brace = true; regex.push_str("(?:"); }
                '}' if brace => { brace = false; regex.push(')'); }
                ',' if brace => regex.push('|'),
                '{' | '}' => return Err("通配符花括号不匹配".into()),
                _ => regex.push_str(&regex::escape(&c.to_string())),
            }
        }
        regex.push_str(r"\z");
        Self::compile(&regex, ignore_case)
    }

    /// 返回第一个命中的字节位置。
    pub fn find(&self, text: &str) -> Option<usize> {
        self.0.find(text).map(|m| m.start())
    }

    /// 限制编译后的模式大小。
    fn compile(pattern: &str, ignore_case: bool) -> Result<Self, String> {
        RegexBuilder::new(pattern).case_insensitive(ignore_case).size_limit(1 << 20)
            .build().map(Self).map_err(|err| err.to_string())
    }
}

/// 将通配字符组限制在单个路径段。
fn glob_class(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, String> {
    let negated = chars.next_if_eq(&'!').is_some() || chars.next_if_eq(&'^').is_some();
    let mut class = String::new();
    for ch in chars.by_ref() {
        match ch {
            ']' if !class.is_empty() => {
                let prefix = if negated { "^" } else { "" };
                return Ok(format!("[[{prefix}{class}]&&[^/]]"));
            }
            '-' => class.push('-'),
            _ => class.push_str(&regex::escape(&ch.to_string())),
        }
    }
    Err("通配符字符组缺少结束括号".into())
}
