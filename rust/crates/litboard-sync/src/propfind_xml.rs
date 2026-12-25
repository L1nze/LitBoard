//! WebDAV 多状态清单解析，区分成功属性、失败响应与完整页。

use crate::sanitize::safe_cloud_name;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::BTreeMap;

/// 请求目录类型、对象版本与字节长度。
pub const PROPFIND_BODY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/><d:getetag/><d:getcontentlength/></d:prop></d:propfind>";

/// 单层 PROPFIND 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropfindListing {
    /// 对象相对路径及成功属性返回的版本。
    pub files: BTreeMap<String, String>,
    /// 对象相对路径及成功属性返回的字节长度。
    pub sizes: BTreeMap<String, u64>,
    /// 子目录相对路径。
    pub folders: Vec<String>,
    /// 本页原始响应数。
    pub response_count: usize,
}

#[derive(Default)]
struct Properties {
    etag: String,
    size: String,
    collection: Option<bool>,
    status: String,
}

#[derive(Default)]
struct ResponseState {
    href: String,
    status: String,
    properties: Vec<Properties>,
}

/// 解析基目录的一层清单。
pub fn parse_propfind_entries(xml: &str, base_url: &str, verify_listing: bool) -> Option<PropfindListing> {
    parse_folder_entries(xml, base_url, base_url, verify_listing)
}

/// 核验指定子目录的一层响应。
pub(crate) fn parse_folder_entries(xml: &str, base_url: &str, folder_url: &str, strict: bool) -> Option<PropfindListing> {
    let responses = collect_responses(xml)?;
    let mut listing = PropfindListing { response_count: responses.len(), ..Default::default() };
    let mut seen_self = false;
    for response in responses {
        let Some(relative) = relative_href_path(&response.href, folder_url) else {
            if strict { return None; }
            continue;
        };
        let Some(properties) = successful_properties(&response, strict) else {
            if strict { return None; }
            continue;
        };
        if relative.is_empty() {
            if strict && (seen_self || properties.collection != Some(true)) { return None; }
            seen_self = true;
            continue;
        }
        let path = relative_href_path(&response.href, base_url)?;
        if !insert_entry(&mut listing, &path, &relative, &properties, strict) { return None; }
    }
    Some(listing)
}

/// 只合并成功 propstat 的属性。
fn successful_properties(response: &ResponseState, strict: bool) -> Option<Properties> {
    if strict && !response.status.is_empty() { return None; }
    let mut merged = Properties::default();
    for prop in &response.properties {
        let status = parse_http_status(&prop.status);
        if !status.is_some_and(|s| (200..300).contains(&s)) {
            if strict && status.is_none() { return None; }
            continue;
        }
        if strict && ((!merged.etag.is_empty() && !prop.etag.is_empty() && merged.etag != prop.etag)
            || (merged.collection.is_some() && prop.collection.is_some() && merged.collection != prop.collection)) {
            return None;
        }
        if !prop.etag.is_empty() { merged.etag = prop.etag.clone(); }
        if !prop.size.is_empty() { merged.size = prop.size.clone(); }
        if prop.collection.is_some() { merged.collection = prop.collection; }
    }
    if strict && merged.collection.is_none() { return None; }
    Some(merged)
}

/// 拒绝重复路径、越界与无法安全分类的条目。
fn insert_entry(listing: &mut PropfindListing, path: &str, relative: &str, prop: &Properties, strict: bool) -> bool {
    let trimmed = path.trim_end_matches('/');
    let Some(name) = safe_cloud_name(trimmed) else { return !strict; };
    if strict && (name != trimmed || relative.trim_end_matches('/').contains('/')
        || listing.files.contains_key(&name) || listing.folders.contains(&name)) {
        return false;
    }
    if prop.collection == Some(true) || (!strict && path.ends_with('/')) {
        listing.folders.push(name);
    } else {
        if strict && path.ends_with('/') { return false; }
        if let Ok(len) = prop.size.trim().parse::<u64>() { listing.sizes.insert(name.clone(), len); }
        listing.files.insert(name, prop.etag.trim().to_owned());
    }
    true
}

/// 读取闭合的单个 multistatus 文档。
fn collect_responses(xml: &str) -> Option<Vec<ResponseState>> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut stack = Vec::new();
    let mut current = ResponseState::default();
    let mut root_seen = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                let tag = local_name(e.name().as_ref());
                visit_start(&mut current, &stack, &tag, &mut root_seen)?;
                stack.push(tag);
            }
            Event::Empty(e) => visit_empty(&mut current, &stack, &local_name(e.name().as_ref()), &mut root_seen)?,
            Event::Text(e) => add_text(&mut current, &stack, e.as_ref())?,
            Event::CData(e) => add_text(&mut current, &stack, e.as_ref())?,
            Event::GeneralRef(e) => {
                let entity = format!("&{};", e.as_ref());
                add_text(&mut current, &stack, &quick_xml::escape::unescape(&entity).ok()?)?;
            }
            Event::End(_) => if stack.pop()?.as_str() == "response" { out.push(std::mem::take(&mut current)); },
            Event::Eof => return (root_seen && stack.is_empty()).then_some(out),
            Event::DocType(_) => return None,
            _ => {}
        }
    }
}

/// 空响应缺少 href，不能作为完整条目。
fn visit_empty(current: &mut ResponseState, stack: &[String], tag: &str, root_seen: &mut bool) -> Option<()> {
    if tag == "response" { return None; }
    visit_start(current, stack, tag, root_seen)
}

/// 校验文档只有一个 multistatus 根节点。
fn visit_start(current: &mut ResponseState, stack: &[String], tag: &str, root_seen: &mut bool) -> Option<()> {
    if stack.is_empty() {
        if *root_seen || tag != "multistatus" { return None; }
        *root_seen = true;
        return Some(());
    }
    start_tag(current, stack, tag)
}

/// 在合法响应与属性块内记录目录类型。
fn start_tag(current: &mut ResponseState, stack: &[String], tag: &str) -> Option<()> {
    let parent = stack.last().map(String::as_str);
    match tag {
        "response" if stack.len() != 1 => return None,
        "href" if parent != Some("response") || !current.href.is_empty() => return None,
        "propstat" if parent == Some("response") => current.properties.push(Properties::default()),
        "propstat" => return None,
        "resourcetype" if parent == Some("prop") && stack.iter().rev().nth(1).is_some_and(|s| s == "propstat") => current.properties.last_mut()?.collection = Some(false),
        "collection" if parent == Some("resourcetype") => current.properties.last_mut()?.collection = Some(true),
        _ => {}
    }
    Some(())
}

/// 按所属 propstat 记录属性文本。
fn add_text(current: &mut ResponseState, stack: &[String], text: &str) -> Option<()> {
    if stack.is_empty() && !text.trim().is_empty() { return None; }
    let tag = stack.last().map(String::as_str);
    let parent = stack.iter().rev().nth(1).map(String::as_str);
    match (parent, tag) {
        (Some("response"), Some("href")) => current.href.push_str(text),
        (Some("response"), Some("status")) => current.status.push_str(text),
        (Some("prop"), Some("getetag")) => if let Some(prop) = current.properties.last_mut() { prop.etag.push_str(text); },
        (Some("prop"), Some("getcontentlength")) => if let Some(prop) = current.properties.last_mut() { prop.size.push_str(text); },
        (Some("propstat"), Some("status")) => if let Some(prop) = current.properties.last_mut() { prop.status.push_str(text); },
        _ => {}
    }
    Some(())
}

/// 剥离命名空间前缀。
fn local_name(text: &str) -> String {
    text.rsplit(':').next().unwrap_or(text).to_ascii_lowercase()
}

/// 解析 HTTP 状态行。
fn parse_http_status(line: &str) -> Option<u16> {
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") { return None; }
    parts.next()?.parse().ok()
}

/// 拆分绝对 URL 的源站与路径。
fn origin_path(url: &str) -> (Option<&str>, &str) {
    if let Some((scheme, rest)) = url.split_once("://") {
        let offset = rest.find('/').map_or(url.len(), |i| scheme.len() + 3 + i);
        (Some(&url[..offset]), &url[offset..])
    } else { (None, url) }
}

/// 计算同源 href 的相对解码路径。
fn relative_href_path(href: &str, base_url: &str) -> Option<String> {
    let (href_origin, href_path) = origin_path(href.trim());
    let (base_origin, base_path) = origin_path(base_url);
    if href_origin.is_some() && href_origin != base_origin { return None; }
    let href = percent_decode(href_path)?;
    let base = percent_decode(base_path.trim_end_matches('/'))?;
    if href.trim_end_matches('/') == base { return Some(String::new()); }
    href.strip_prefix(&format!("{base}/")).map(str::to_owned)
}

/// 解码 UTF-8 百分号路径。
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_val(*bytes.get(i + 1)?)?;
            let lo = hex_val(*bytes.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else { out.push(bytes[i]); i += 1; }
    }
    String::from_utf8(out).ok()
}

/// 转换十六进制字符。
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
