//! BibTeX 条目、宏和字段值的语法解析。

use std::collections::BTreeMap;

pub(super) type Fields = BTreeMap<String, String>;

pub(super) struct Entry<'a> {
    pub kind: &'a str,
    pub key: &'a str,
    pub fields: Fields,
}

/// 扫描引文条目，解析字符串宏并跳过注释。
pub(super) fn entries(input: &str) -> Vec<Entry<'_>> {
    let mut entries = Vec::new();
    let mut strings = Fields::new();
    let mut rest = input;
    while let Some(start) = rest.find(['@', '%']) {
        rest = &rest[start..];
        if rest.starts_with('%') {
            rest = skip_line(rest);
            continue;
        }
        rest = &rest[1..];
        let Some((kind, body, after)) = entry_body(rest) else {
            continue;
        };
        rest = after;
        if kind.eq_ignore_ascii_case("string") {
            strings.extend(parse_fields(body, &strings));
        } else if !kind.eq_ignore_ascii_case("comment") && !kind.eq_ignore_ascii_case("preamble") {
            entries.extend(parse_entry(kind, body, &strings));
        }
    }
    entries
}

/// 提取条目类型、配对括号内正文及剩余文本。
fn entry_body(rest: &str) -> Option<(&str, &str, &str)> {
    let type_end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let kind = &rest[..type_end];
    let after = trim_layout(&rest[type_end..]);
    let open @ ('{' | '(') = after.chars().next()? else {
        return None;
    };
    if kind.is_empty() {
        return None;
    }
    let end = group_end(&after[1..], open, true)?;
    Some((kind, &after[1..1 + end], &after[end + 2..]))
}

/// 从正文解析有效引用键和非空字段集合。
fn parse_entry<'a>(kind: &'a str, body: &'a str, strings: &Fields) -> Option<Entry<'a>> {
    let (key, fields) = body.split_once(',')?;
    let key = key.trim();
    let fields = parse_fields(fields, strings);
    (!key.is_empty() && !fields.is_empty()).then_some(Entry { kind, key, fields })
}

/// 判断字段是否由一对完整外层花括号包裹。
pub(super) fn fully_braced(raw: &str) -> bool {
    raw.strip_prefix('{')
        .is_some_and(|rest| group_end(rest, '{', false).is_some_and(|end| end + 1 == rest.len()))
}

/// 查找条目或字段的结束符，保护嵌套花括号、引号和转义字符。
fn group_end(text: &str, open: char, entry: bool) -> Option<usize> {
    let mut group = GroupDepth {
        braces: 0,
        parens: 0,
        quoted: open == '"',
    };
    let mut chars = text.char_indices();
    while let Some((offset, ch)) = chars.next() {
        if ch == '\\' {
            chars.next();
        } else if ch == '%' && entry && group.braces == 0 && !group.quoted {
            for (_, ch) in chars.by_ref() {
                if ch == '\n' {
                    break;
                }
            }
        } else if group.ends_at(ch, open, entry) {
            return Some(offset);
        }
    }
    None
}

struct GroupDepth {
    braces: usize,
    parens: usize,
    quoted: bool,
}

impl GroupDepth {
    /// 跟踪括号深度及引号状态并判定结束符。
    fn ends_at(&mut self, ch: char, open: char, entry: bool) -> bool {
        match ch {
            '{' => self.braces += 1,
            '}' if self.braces > 0 => self.braces -= 1,
            '}' if open == '{' && !self.quoted => return true,
            '"' if self.braces == 0 && (entry || open == '"') => {
                if open == '"' {
                    return true;
                }
                self.quoted = !self.quoted;
            }
            '(' if open == '(' && self.braces == 0 && !self.quoted => self.parens += 1,
            ')' if open == '(' && self.braces == 0 && !self.quoted => {
                if self.parens == 0 {
                    return true;
                }
                self.parens -= 1;
            }
            _ => {}
        }
        false
    }
}

/// 跳过当前行并返回下一行起始文本。
fn skip_line(text: &str) -> &str {
    text.find('\n').map_or("", |i| &text[i + 1..])
}

/// 跳过前导空白与百分号注释行。
fn trim_layout(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if !text.starts_with('%') {
            return text;
        }
        text = skip_line(text);
    }
}

/// 连续解析合法字段名和非空字段值。
fn parse_fields(body: &str, strings: &Fields) -> Fields {
    let mut fields = Fields::new();
    let mut rest = trim_layout(body);
    while !rest.is_empty() {
        rest = trim_layout(rest.trim_start_matches(','));
        let Some(eq) = rest.find('=') else { break };
        let name = rest[..eq].trim().to_ascii_lowercase();
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        {
            break;
        }
        let Some((value, after)) = read_value(trim_layout(&rest[eq + 1..]), strings) else {
            break;
        };
        if !value.trim().is_empty() {
            fields.insert(name, value);
        }
        rest = trim_layout(after);
        if !rest.is_empty() && !rest.starts_with(',') {
            break;
        }
    }
    fields
}

/// 读取括号、引号或裸值，展开宏并拼接片段。
fn read_value<'a>(mut rest: &'a str, strings: &Fields) -> Option<(String, &'a str)> {
    let mut value = String::new();
    loop {
        let (part, after) = if let Some(open @ ('{' | '"')) = rest.chars().next() {
            let end = group_end(&rest[1..], open, false)? + 1;
            (&rest[1..end], &rest[end + 1..])
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | '#' | '%'))
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let bare = &rest[..end];
            (
                strings
                    .get(&bare.to_ascii_lowercase())
                    .map_or(bare, String::as_str),
                &rest[end..],
            )
        };
        value.push_str(part);
        rest = trim_layout(after);
        let Some(after_hash) = rest.strip_prefix('#') else {
            return Some((value, rest));
        };
        rest = trim_layout(after_hash);
    }
}
