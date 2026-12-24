//! 纯 Rust HTML / CSL 富文本转 RTF 引擎：支持上标、下标、斜体、加粗、小型大写与 Unicode 转义。
//! 输出标准 `{\rtf1\ansi ...}` 文档或片段，供 Microsoft Word 域结果无损渲染上标引文与斜体刊名。

#![forbid(unsafe_code)]

/// 将 HTML / CSL 富文本片段转换为标准完整 RTF 文档（`{\rtf1\ansi ...}`）。
pub fn html_or_csl_to_rtf(input: &str) -> String {
    let body = html_or_csl_to_rtf_fragment(input);
    format!(r"{{\rtf1\ansi\deff0 {body}}}")
}

/// 将 HTML / CSL 富文本片段转换为不含外层壳的 RTF 控制流片段（供参考文献逐条拼接）。
pub fn html_or_csl_to_rtf_fragment(input: &str) -> String {
    let trimmed = input.trim();
    let mut out = String::with_capacity(trimmed.len() + 32);
    let mut cursor = 0usize;
    let mut saw_left_margin = false;
    while let Some(rel) = trimmed[cursor..].find('<') {
        let start = cursor + rel;
        push_escaped_text(&trimmed[cursor..start], &mut out);
        let Some(end_rel) = trimmed[start..].find('>') else {
            push_escaped_text(&trimmed[start..], &mut out);
            cursor = trimmed.len();
            break;
        };
        let end = start + end_rel + 1;
        apply_html_tag(&trimmed[start + 1..end - 1], &mut saw_left_margin, &mut out);
        cursor = end;
    }
    push_escaped_text(&trimmed[cursor..], &mut out);
    out.trim().to_owned()
}

/// 将单个 HTML 标签映射到 RTF 控制字。
fn apply_html_tag(raw_tag: &str, saw_left_margin: &mut bool, out: &mut String) {
    let tag = raw_tag.trim();
    let closing = tag.starts_with('/');
    let body = tag.trim_start_matches('/').trim_end_matches('/').trim();
    let name = body.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if !closing && body.contains("csl-left-margin") {
        *saw_left_margin = true;
    } else if !closing && body.contains("csl-right-inline") && *saw_left_margin {
        out.push_str(r"\tab ");
        *saw_left_margin = false;
    }
    let ctrl = match (name.as_str(), closing) {
        ("sup", false) => r"\super ",
        ("sup", true) | ("sub", true) => r"\nosupersub ",
        ("sub", false) => r"\sub ",
        ("i" | "em", false) => r"\i ",
        ("i" | "em", true) => r"\i0 ",
        ("b" | "strong", false) => r"\b ",
        ("b" | "strong", true) => r"\b0 ",
        ("u", false) => r"\ul ",
        ("u", true) => r"\ulnone ",
        ("sc" | "smallcaps", false) => r"\scaps ",
        ("sc" | "smallcaps", true) => r"\scaps0 ",
        ("span", false) if body.to_ascii_lowercase().contains("small-caps") => r"\scaps ",
        ("span", true) => r"\scaps0 ",
        ("br", _) => r"\line ",
        _ => "",
    };
    out.push_str(ctrl);
}

/// 解码 HTML 实体并按 RTF ASCII + `\uc0\uN{}` 规范安全转义文本片段。
fn push_escaped_text(chunk: &str, out: &mut String) {
    if chunk.is_empty() || (chunk.chars().all(char::is_whitespace) && chunk.contains('\n')) {
        return;
    }
    let decoded = decode_html_entities(chunk);
    for ch in decoded.chars() {
        escape_rtf_char(ch, out);
    }
}

/// 按 RTF 1.x 规范转义单个字符（非 ASCII 走 UTF-16 有符号 `\uc0\uN{}`）。
fn escape_rtf_char(ch: char, out: &mut String) {
    match ch {
        '\\' => out.push_str(r"\\"),
        '{' => out.push_str(r"\{"),
        '}' => out.push_str(r"\}"),
        '\n' | '\t' => out.push(' '),
        c if (c as u32) < 0x20 => {}
        c if c.is_ascii() => out.push(c),
        c => {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!(r"\uc0\u{}{{}}", *unit as i16));
            }
        }
    }
}

/// 解码常见 HTML 命名实体与十进制/十六进制数字字符引用。
fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') && semi > 0 && semi <= 10 {
            let entity = &after[..semi];
            if let Some(ch) = decode_single_entity(entity) {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 将单个实体名或数字码点解码为字符。
fn decode_single_entity(entity: &str) -> Option<char> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        return char::from_u32(code);
    }
    match entity.to_ascii_lowercase().as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => None,
    }
}
