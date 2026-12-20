//! 纯 Rust PDF 对象扫描器：解析间接对象、FlateDecode 流、页面树、元数据与目录。

use crate::annotations::parse_page_annotations;
use crate::dict::{
    extract_array, extract_box, extract_int, extract_pdf_string, extract_ref, find_bytes, has_type,
    is_ws_or_delim, parse_refs, skip_ws,
};
use crate::types::{PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation};
use crate::PdfSysError;
use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::Read;

/// 解析后的单页结构。
pub(crate) struct ParsedPage {
    pub obj_num: u32,
    pub info: RawPageInfo,
    pub content_stream: Vec<u8>,
    pub annotations: Vec<RawPdfAnnotation>,
}

/// 解析后的整份 PDF 文档。
pub(crate) struct ParsedPdf {
    pub objects: HashMap<u32, PdfObject>,
    pub pages: Vec<ParsedPage>,
    pub metadata: PdfMetadata,
    pub outline: Vec<RawOutlineItem>,
}

/// 间接对象原始切片与可选流数据。
#[derive(Debug, Clone)]
pub(crate) struct PdfObject {
    pub dict: String,
    pub stream: Option<Vec<u8>>,
}

/// 解析完整 PDF 字节流（按间接对象后写覆盖前写支持增量更新）。
pub(crate) fn parse_pdf(bytes: &[u8]) -> Result<ParsedPdf, PdfSysError> {
    if !bytes.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Err(PdfSysError::InvalidPdf("missing %PDF- header".to_owned()));
    }
    let objects = scan_indirect_objects(bytes);
    if has_encryption(bytes, &objects) {
        return Err(PdfSysError::PasswordRequired);
    }
    let page_ids = collect_page_ids(&objects);
    if page_ids.is_empty() {
        return Err(PdfSysError::InvalidPdf("no /Page objects found".to_owned()));
    }
    let pages = build_pages(&objects, &page_ids);
    let metadata = extract_metadata(&objects);
    let outline = extract_outline(&objects, &page_ids);
    Ok(ParsedPdf { objects, pages, metadata, outline })
}

/// 检测文档是否带有 `/Encrypt` 加密标记。
fn has_encryption(bytes: &[u8], objects: &HashMap<u32, PdfObject>) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.contains("/Encrypt ") || objects.values().any(|o| o.dict.contains("/Filter /Standard"))
}

/// 扫描全部 `N G obj ... endobj`，同号对象后者覆盖前者（自然兼容增量更新）。
pub(crate) fn scan_indirect_objects(bytes: &[u8]) -> HashMap<u32, PdfObject> {
    let mut map = HashMap::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((obj_num, body_start)) = find_next_obj_header(bytes, pos) else {
            break;
        };
        let Some(end_pos) = find_bytes(bytes, body_start, b"endobj") else {
            break;
        };
        map.insert(obj_num, split_object_body(&bytes[body_start..end_pos]));
        pos = end_pos + 6;
    }
    map
}

/// 查找下一个形如 `N G obj` 的对象起始位置。
fn find_next_obj_header(bytes: &[u8], from: usize) -> Option<(u32, usize)> {
    let mut pos = from;
    while let Some(rel) = find_bytes(bytes, pos, b" obj") {
        let obj_end = rel + 4;
        if obj_end < bytes.len() && !is_ws_or_delim(bytes[obj_end]) {
            pos = obj_end;
            continue;
        }
        if let Some(num) = parse_obj_num_before(bytes, rel) {
            return Some((num, skip_ws(bytes, obj_end)));
        }
        pos = obj_end;
    }
    None
}

/// 回溯解析 `N G` 中的对象号 `N`。
fn parse_obj_num_before(bytes: &[u8], rel: usize) -> Option<u32> {
    let line_start = bytes[..rel]
        .iter()
        .rposition(|&b| b == b'\n' || b == b'\r')
        .map_or(0, |i| i + 1);
    let prefix = std::str::from_utf8(&bytes[line_start..rel]).ok()?.trim();
    let mut parts = prefix.split_whitespace();
    let num: u32 = parts.next()?.parse().ok()?;
    let _gen: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(num)
}

/// 拆分对象体为字典文本与解压后的流数据。
fn split_object_body(body: &[u8]) -> PdfObject {
    if let Some(stream_kw) = find_bytes(body, 0, b"stream") {
        let dict = String::from_utf8_lossy(&body[..stream_kw]).into_owned();
        let mut data_start = stream_kw + 6;
        if body.get(data_start) == Some(&b'\r') {
            data_start += 1;
        }
        if body.get(data_start) == Some(&b'\n') {
            data_start += 1;
        }
        let data_end = find_bytes(body, data_start, b"endstream").unwrap_or(body.len());
        let stream = decode_stream(&dict, &body[data_start..data_end]);
        PdfObject {
            dict,
            stream: Some(stream),
        }
    } else {
        PdfObject {
            dict: String::from_utf8_lossy(body).into_owned(),
            stream: None,
        }
    }
}

/// 根据 `/Filter /FlateDecode` 解压流，失败时回退原始字节。
fn decode_stream(dict: &str, raw: &[u8]) -> Vec<u8> {
    if dict.contains("/FlateDecode") {
        let mut decoder = ZlibDecoder::new(raw);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    raw.to_vec()
}

/// 收集页面对象号序列，优先按 `/Catalog -> /Pages -> /Kids` 顺序遍历。
fn collect_page_ids(objects: &HashMap<u32, PdfObject>) -> Vec<u32> {
    let root_pages = objects.values().find_map(|obj| {
        if has_type(&obj.dict, "Catalog") {
            extract_ref(&obj.dict, "/Pages")
        } else {
            None
        }
    });
    let mut ids = Vec::new();
    if let Some(pages_id) = root_pages {
        walk_pages_tree(objects, pages_id, &mut ids, 0);
    }
    if ids.is_empty() {
        let mut fallback: Vec<u32> = objects
            .iter()
            .filter(|(_, o)| has_type(&o.dict, "Page"))
            .map(|(&id, _)| id)
            .collect();
        fallback.sort_unstable();
        return fallback;
    }
    ids
}

/// 递归展开 `/Pages` 树中的 `/Kids` 引用（深度上限 32 防环）。
fn walk_pages_tree(
    objects: &HashMap<u32, PdfObject>,
    node_id: u32,
    out: &mut Vec<u32>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    let Some(obj) = objects.get(&node_id) else {
        return;
    };
    if has_type(&obj.dict, "Page") {
        out.push(node_id);
        return;
    }
    if let Some(kids) = extract_array(&obj.dict, "/Kids") {
        for kid in parse_refs(kids) {
            walk_pages_tree(objects, kid, out, depth + 1);
        }
    }
}

/// 构造全部页面模型。
fn build_pages(objects: &HashMap<u32, PdfObject>, page_ids: &[u32]) -> Vec<ParsedPage> {
    page_ids
        .iter()
        .enumerate()
        .filter_map(|(idx, &obj_num)| {
            let obj = objects.get(&obj_num)?;
            let bounds = extract_box(&obj.dict, "/CropBox")
                .or_else(|| extract_box(&obj.dict, "/MediaBox"))
                .unwrap_or([0.0, 0.0, 595.0, 842.0]);
            let rotate = extract_int(&obj.dict, "/Rotate")
                .map(|r| (r.rem_euclid(360) / 90 * 90) as u16)
                .unwrap_or(0);
            let h = bounds[3] - bounds[1];
            let info = RawPageInfo {
                bounds,
                transform: [1.0, 0.0, 0.0, -1.0, -bounds[0], h + bounds[1]],
                rotate,
            };
            Some(ParsedPage {
                obj_num,
                info,
                content_stream: collect_page_contents(objects, &obj.dict),
                annotations: parse_page_annotations(objects, &obj.dict, idx),
            })
        })
        .collect()
}

/// 合并单页的一个或多个 `/Contents` 流。
fn collect_page_contents(objects: &HashMap<u32, PdfObject>, dict: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let refs = if let Some(arr) = extract_array(dict, "/Contents") {
        parse_refs(arr)
    } else if let Some(single) = extract_ref(dict, "/Contents") {
        vec![single]
    } else {
        Vec::new()
    };
    for id in refs {
        if let Some(stream) = objects.get(&id).and_then(|o| o.stream.as_ref()) {
            out.extend_from_slice(stream);
            out.push(b'\n');
        }
    }
    out
}

/// 提取 `/Info` 字典中的标题与作者。
fn extract_metadata(objects: &HashMap<u32, PdfObject>) -> PdfMetadata {
    let mut meta = PdfMetadata::default();
    for obj in objects.values() {
        let is_info = !has_type(&obj.dict, "Annot")
            && !obj.dict.contains("/Dest")
            && !obj.dict.contains("/Parent");
        if meta.title.is_empty() && is_info && obj.dict.contains("/Title") {
            meta.title = extract_pdf_string(&obj.dict, "/Title").unwrap_or_default();
        }
        if meta.author.is_empty() && obj.dict.contains("/Author") {
            meta.author = extract_pdf_string(&obj.dict, "/Author").unwrap_or_default();
        }
    }
    meta
}

/// 解析 `/Outlines` 链表结构。
fn extract_outline(objects: &HashMap<u32, PdfObject>, page_ids: &[u32]) -> Vec<RawOutlineItem> {
    let first = objects
        .values()
        .find_map(|o| has_type(&o.dict, "Catalog").then(|| extract_ref(&o.dict, "/Outlines")).flatten())
        .and_then(|id| objects.get(&id))
        .and_then(|o| extract_ref(&o.dict, "/First"));
    first.map(|s| walk_outline_chain(objects, s, page_ids, 0)).unwrap_or_default()
}

/// 按 `/Next` 与 `/First` 链表递归读取大纲条目。
fn walk_outline_chain(
    objects: &HashMap<u32, PdfObject>,
    start: u32,
    page_ids: &[u32],
    depth: usize,
) -> Vec<RawOutlineItem> {
    let mut items = Vec::new();
    let (mut cur, mut steps) = (Some(start), 0usize);
    while depth <= 12 && steps <= 1024 {
        let Some(obj) = cur.and_then(|id| objects.get(&id)) else { break };
        steps += 1;
        let title = extract_pdf_string(&obj.dict, "/Title").unwrap_or_default();
        let page = extract_array(&obj.dict, "/Dest")
            .and_then(|a| parse_refs(a).into_iter().next())
            .and_then(|pid| page_ids.iter().position(|&p| p == pid));
        let children = extract_ref(&obj.dict, "/First")
            .map(|c| walk_outline_chain(objects, c, page_ids, depth + 1))
            .unwrap_or_default();
        items.push(RawOutlineItem { title, page, children });
        cur = extract_ref(&obj.dict, "/Next");
    }
    items
}
