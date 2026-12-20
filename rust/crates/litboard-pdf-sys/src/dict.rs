//! PDF 字典、引用、数组、字面串与 UTF-16BE 十六进制串编解码工具。

/// 检查字典中 `/Type /Name` 精确匹配。
pub(crate) fn has_type(dict: &str, name: &str) -> bool {
    let needle = format!("/Type /{name}");
    let Some(pos) = dict.find(&needle) else {
        return false;
    };
    let after = pos + needle.len();
    dict.as_bytes()
        .get(after)
        .is_none_or(|&b| is_ws_or_delim(b))
}

/// 从字典提取单个对象引用 `/Key N G R`。
pub(crate) fn extract_ref(dict: &str, key: &str) -> Option<u32> {
    let rest = find_dict_value(dict, key)?;
    parse_refs(rest).into_iter().next()
}

/// 从字典提取 `[ ... ]` 数组片段。
pub(crate) fn extract_array<'a>(dict: &'a str, key: &str) -> Option<&'a str> {
    let rest = find_dict_value(dict, key)?.trim_start();
    if !rest.starts_with('[') {
        return None;
    }
    let mut depth = 0usize;
    for (idx, b) in rest.bytes().enumerate() {
        if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(&rest[1..idx]);
            }
        }
    }
    None
}

/// 从字典提取 4 元边界数组（如 `/MediaBox`）。
pub(crate) fn extract_box(dict: &str, key: &str) -> Option<[f64; 4]> {
    let arr = extract_array(dict, key)?;
    let nums = parse_f64_list(arr);
    if nums.len() >= 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

/// 从字典提取整数字段。
pub(crate) fn extract_int(dict: &str, key: &str) -> Option<i32> {
    let rest = find_dict_value(dict, key)?.trim_start();
    rest.split_whitespace().next()?.parse().ok()
}

/// 从字典提取 PDF 字面串 `(...)` 或十六进制串 `<...>`。
pub(crate) fn extract_pdf_string(dict: &str, key: &str) -> Option<String> {
    let rest = find_dict_value(dict, key)?.trim_start();
    if let Some(after) = rest.strip_prefix('(') {
        return Some(decode_literal_string(after).0);
    }
    if let Some(after) = rest.strip_prefix('<') {
        let end = after.find('>')?;
        return Some(decode_hex_string(&after[..end]));
    }
    None
}

/// 定位字典键后的值起始切片。
pub(crate) fn find_dict_value<'a>(dict: &'a str, key: &str) -> Option<&'a str> {
    let mut offset = 0usize;
    while let Some(rel) = dict[offset..].find(key) {
        let end = offset + rel + key.len();
        if dict.as_bytes().get(end).is_none_or(|&b| is_ws_or_delim(b)) {
            return Some(&dict[end..]);
        }
        offset = end;
    }
    None
}

/// 解析文本中全部 `N G R` 对象引用。
pub(crate) fn parse_refs(input: &str) -> Vec<u32> {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if tokens[i + 2] == "R"
            && let (Ok(num), Ok(_gen)) = (tokens[i].parse::<u32>(), tokens[i + 1].parse::<u32>())
        {
            out.push(num);
            i += 3;
            continue;
        }
        i += 1;
    }
    out
}

/// 解析空白分隔的浮点数列表。
pub(crate) fn parse_f64_list(input: &str) -> Vec<f64> {
    input
        .split(|c: char| c.is_ascii_whitespace() || c == '[' || c == ']')
        .filter_map(|s| s.parse::<f64>().ok())
        .collect()
}

/// 解码 PDF 字面串（处理转义与嵌套括号），返回解码字符串与消耗字节数。
pub(crate) fn decode_literal_string(s: &str) -> (String, usize) {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 1usize;
    let mut i = 0usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => {
                i += 1;
                out.push(unescape_literal(bytes[i]));
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b')');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    (decode_pdf_bytes(&out), i)
}

/// 翻译单个字面串转义字符。
fn unescape_literal(b: u8) -> u8 {
    match b {
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        other => other,
    }
}

/// 解码 PDF 十六进制串（支持 UTF-16BE BOM、无 BOM CIDFont UTF-16BE 与 UTF-8）。
pub(crate) fn decode_hex_string(hex: &str) -> String {
    let clean: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut bytes = Vec::with_capacity(clean.len().div_ceil(2));
    let mut chars = clean.chars();
    while let Some(hi) = chars.next() {
        let lo = chars.next().unwrap_or('0');
        if let Ok(b) = u8::from_str_radix(&format!("{hi}{lo}"), 16) {
            bytes.push(b);
        }
    }
    if !bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 && bytes.len().is_multiple_of(2) && std::str::from_utf8(&bytes).is_err() {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    decode_pdf_bytes(&bytes)
}

/// 将 PDF 原始字节按 UTF-16BE BOM 或 UTF-8 解码为字符串。
pub(crate) fn decode_pdf_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 将字符串编码为带 UTF-16BE BOM 的 PDF 十六进制串。
pub(crate) fn encode_utf16_hex(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        out.push_str(&format!("{unit:04X}"));
    }
    out.push('>');
    out
}

/// 在字节切片中从指定位置搜索子串。
pub(crate) fn find_bytes(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|rel| from + rel)
}

/// 跳过空白字符。
pub(crate) fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

/// 判断字节是否为 PDF 空白或分隔符。
pub(crate) fn is_ws_or_delim(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'/' | b'<' | b'>' | b'[' | b']' | b'(' | b')')
}
