//! 校验并规范 WebDAV 子目录，供设置保存和请求共用。

const INVALID_FOLDER: &str = "WebDAV 同步目录格式无效";

/// 保留合法目录层级和已有百分号编码。
pub(crate) fn normalize_webdav_folder(value: &str) -> Result<String, String> {
    let folder = value.trim().replace('\\', "/");
    let folder = folder.trim_matches('/');
    if folder.is_empty() {
        return Ok("LitBoard".into());
    }
    if folder.encode_utf16().count() > 200 || folder.contains(['?', '#']) {
        return Err(INVALID_FOLDER.into());
    }
    let segments = folder.split('/').map(|segment| {
        if !safe_segment(segment) {
            return Err(INVALID_FOLDER.to_owned());
        }
        Ok(encode_edge_spaces(segment))
    }).collect::<Result<Vec<_>, _>>()?;
    let folder = segments.join("/");
    if folder.encode_utf16().count() > 200 {
        return Err(INVALID_FOLDER.into());
    }
    Ok(folder)
}

/// 逐层检查编码可能隐藏的路径边界。
fn safe_segment(segment: &str) -> bool {
    let mut bytes = segment.as_bytes().to_vec();
    let mut strict = true;
    loop {
        if matches!(bytes.as_slice(), b"" | b"." | b"..")
            || bytes.iter().any(|b| matches!(b, b'/' | b'\\') || b.is_ascii_control())
            || std::str::from_utf8(&bytes).is_ok_and(|s| s.chars().any(char::is_control))
        {
            return false;
        }
        let Some(decoded) = decode_segment(&bytes, strict) else { return false };
        if strict && std::str::from_utf8(&decoded).is_err() {
            return false;
        }
        if decoded == bytes {
            return true;
        }
        bytes = decoded;
        strict = false;
    }
}

/// 解出有效百分号编码供安全检查。
fn decode_segment(segment: &[u8], strict: bool) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(segment.len());
    let mut offset = 0;
    while offset < segment.len() {
        if segment[offset] == b'%' {
            let mut byte = [0];
            if let Some(digits) = segment.get(offset + 1..offset + 3)
                && hex::decode_to_slice(digits, &mut byte).is_ok()
            {
                decoded.push(byte[0]);
                offset += 3;
                continue;
            }
            if strict { return None; }
        }
        decoded.push(segment[offset]);
        offset += 1;
    }
    Some(decoded)
}

/// 编码段边空白，避免目录请求裁去它。
fn encode_edge_spaces(segment: &str) -> String {
    let start = segment.len() - segment.trim_start().len();
    let end = start + segment[start..].trim_end().len();
    let mut encoded = String::with_capacity(segment.len());
    for (offset, ch) in segment.char_indices() {
        if (start..end).contains(&offset) {
            encoded.push(ch);
        } else {
            for &byte in ch.encode_utf8(&mut [0; 4]).as_bytes() {
                encoded.push('%');
                encoded.push_str(&hex::encode_upper([byte]));
            }
        }
    }
    encoded
}
