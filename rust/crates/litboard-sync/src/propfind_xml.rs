//! WebDAV PROPFIND 多状态 XML 解析器：严格依据 `resourcetype` 识别目录而非仅凭尾斜杠。

use crate::sanitize::safe_cloud_name;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::BTreeMap;

/// 标准 WebDAV PROPFIND 请求体（只请求 `resourcetype` 与 `getetag`）。
pub const PROPFIND_BODY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>";

/// 单层 PROPFIND 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropfindListing {
    /// 相对路径到 `getetag` 的映射（无 ETag 时为空串）。
    pub files: BTreeMap<String, String>,
    /// 子目录相对路径列表（按 `resourcetype` 识别）。
    pub folders: Vec<String>,
    /// 本页原始 `<response>` 块计数（用于分页停止判定）。
    pub response_count: usize,
}

/// 单个 `<response>` 块的解析累积态。
#[derive(Default)]
struct ResponseState {
    href: String,
    etag: String,
    is_collection: bool,
    in_resourcetype: bool,
    statuses: Vec<u16>,
    active_tag: String,
}

/// 解析 WebDAV multistatus XML；开启 `verify_listing` 时遇到非 2xx/404 条目返回 `None`。
pub fn parse_propfind_entries(
    xml: &str,
    base_url: &str,
    verify_listing: bool,
) -> Option<PropfindListing> {
    let base_path = normalize_base_path(base_url);
    let responses = collect_responses(xml)?;
    if verify_listing && responses.is_empty() {
        return None;
    }
    let mut listing = PropfindListing {
        files: BTreeMap::new(),
        folders: Vec::new(),
        response_count: responses.len(),
    };
    for resp in responses {
        if verify_listing && !verify_response_statuses(&resp.statuses)? {
            continue;
        }
        apply_response_entry(&resp, &base_path, &mut listing);
    }
    Some(listing)
}

/// 校验单个 `<response>` 的状态行列表：有 2xx 返回 `Some(true)`，全 404 返回 `Some(false)`，其余返回 `None`。
fn verify_response_statuses(statuses: &[u16]) -> Option<bool> {
    if statuses.iter().any(|&s| (200..300).contains(&s)) {
        return Some(true);
    }
    if statuses.is_empty() || statuses.iter().any(|&s| s != 404) {
        return None;
    }
    Some(false)
}

/// 将单条已通过校验的 `<response>` 归类进 `files` 或 `folders`。
fn apply_response_entry(resp: &ResponseState, base_path: &str, listing: &mut PropfindListing) {
    let Some(rel) = relative_href_path(&resp.href, base_path) else {
        return;
    };
    if rel.is_empty() {
        return;
    }
    if resp.is_collection || rel.ends_with('/') {
        if let Some(folder) = safe_cloud_name(rel.trim_end_matches('/')) {
            listing.folders.push(folder);
        }
        return;
    }
    if let Some(name) = safe_cloud_name(&rel) {
        listing.files.insert(name, resp.etag.trim().to_owned());
    }
}

/// 遍历 XML 事件提取所有 `<response>` 块。
fn collect_responses(xml: &str) -> Option<Vec<ResponseState>> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut current: Option<ResponseState> = None;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => handle_start(&local_name(e.name().as_ref()), &mut current),
            Ok(Event::Empty(e)) => handle_empty(&local_name(e.name().as_ref()), &mut current),
            Ok(Event::Text(e)) => {
                let decoded = quick_xml::escape::unescape(e.as_ref()).ok()?;
                handle_text(&decoded, &mut current);
            }
            Ok(Event::End(e)) => handle_end(&local_name(e.name().as_ref()), &mut current, &mut out),
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
    Some(out)
}

/// 处理开始标签。
fn handle_start(tag: &str, current: &mut Option<ResponseState>) {
    if tag == "response" {
        *current = Some(ResponseState::default());
        return;
    }
    let Some(state) = current.as_mut() else {
        return;
    };
    if tag == "resourcetype" {
        state.in_resourcetype = true;
    } else if state.in_resourcetype && tag == "collection" {
        state.is_collection = true;
    }
    state.active_tag = tag.to_owned();
}

/// 处理自闭合标签（如 `<d:collection/>`）。
fn handle_empty(tag: &str, current: &mut Option<ResponseState>) {
    if let Some(state) = current.as_mut()
        && state.in_resourcetype
        && tag == "collection"
    {
        state.is_collection = true;
    }
}

/// 处理标签文本内容。
fn handle_text(text: &str, current: &mut Option<ResponseState>) {
    let Some(state) = current.as_mut() else {
        return;
    };
    match state.active_tag.as_str() {
        "href" => state.href.push_str(text),
        "getetag" => state.etag.push_str(text),
        "status" => {
            if let Some(code) = parse_http_status(text) {
                state.statuses.push(code);
            }
        }
        _ => {}
    }
}

/// 处理结束标签并在 `</response>` 时封存记录。
fn handle_end(tag: &str, current: &mut Option<ResponseState>, out: &mut Vec<ResponseState>) {
    if tag == "response" {
        if let Some(done) = current.take() {
            out.push(done);
        }
        return;
    }
    if let Some(state) = current.as_mut() {
        if tag == "resourcetype" {
            state.in_resourcetype = false;
        }
        state.active_tag.clear();
    }
}

/// 剥离 XML 命名空间前缀并转小写。
fn local_name(text: &str) -> String {
    text.rsplit(':').next().unwrap_or(text).to_ascii_lowercase()
}

/// 从 `HTTP/1.1 200 OK` 解析三位数字状态码。
fn parse_http_status(line: &str) -> Option<u16> {
    let mut parts = line.split_whitespace();
    let proto = parts.next()?;
    if !proto.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse::<u16>().ok()
}

/// 提取 URL 中的标准化路径前缀（带首尾斜杠）。
fn normalize_base_path(url: &str) -> String {
    let path = extract_url_path(url);
    let trimmed = path.trim_end_matches('/');
    format!("{trimmed}/")
}

/// 提取 URL 或相对路径中的路径段。
fn extract_url_path(url: &str) -> &str {
    if let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) {
        rest.find('/').map_or("/", |idx| &rest[idx..])
    } else {
        url
    }
}

/// 计算 `href` 相对基路径的解码后路径（兼容百分号编码的 Unicode 目录名）。
fn relative_href_path(href: &str, base_path: &str) -> Option<String> {
    let decoded_href = percent_decode(extract_url_path(href.trim()))?;
    let decoded_base = percent_decode(base_path).unwrap_or_else(|| base_path.to_owned());
    decoded_href.strip_prefix(&decoded_base).map(str::to_owned)
}

/// 对 URL 路径执行 UTF-8 百分号解码。
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// 将单个 ASCII 十六进制字符转为数值。
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
