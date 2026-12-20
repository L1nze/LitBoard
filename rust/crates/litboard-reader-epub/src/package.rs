//! OPF 包文档与 NCX 目录解析器：提取元数据、Manifest、Spine 与相对路径解析。

use crate::EpubError;
use crate::container::sanitize_zip_entry_name;
use litboard_reader_core::OutlineNode;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;

/// OPF manifest 单条资源描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestItem {
    /// 资源唯一 ID。
    pub id: String,
    /// 相对 OPF 的 href。
    pub href: String,
    /// MIME 类型。
    pub media_type: String,
}

/// OPF spine 单条阅读顺序引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpineItem {
    /// 指向 manifest 的 `idref`。
    pub idref: String,
    /// 是否线性主流程章节。
    pub linear: bool,
}

/// 解析完成的 OPF 包信息。
#[derive(Debug, Clone, Default)]
pub struct OpfPackage {
    /// 书名。
    pub title: String,
    /// 作者。
    pub creator: String,
    /// 语言标识。
    pub language: String,
    /// 清单资源映射（id -> ManifestItem）。
    pub manifest: HashMap<String, ManifestItem>,
    /// 按阅读顺序排列的章节列表。
    pub spine: Vec<SpineItem>,
    /// NCX 目录文件相对 href。
    pub ncx_href: Option<String>,
}

/// 解析 OPF XML，提取元数据、manifest、spine 与 NCX 引用。
pub fn parse_opf(_opf_path: &str, opf_xml: &str) -> Result<OpfPackage, EpubError> {
    let mut reader = Reader::from_str(opf_xml);
    let mut pkg = OpfPackage::default();
    let mut toc_id: Option<String> = None;
    let mut current_meta: Option<String> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_name(e.name().as_ref());
                match name.as_str() {
                    "title" | "creator" | "language" => current_meta = Some(name),
                    "spine" => toc_id = attr_value(&e, "toc"),
                    "item" => push_manifest_item(&e, &mut pkg),
                    "itemref" => push_spine_item(&e, &mut pkg),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "item" {
                    push_manifest_item(&e, &mut pkg);
                } else if name == "itemref" {
                    push_spine_item(&e, &mut pkg);
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(field) = current_meta.as_deref() {
                    let val = crate::xhtml::decode_html_entities(t.as_ref()).trim().to_owned();
                    assign_meta_field(&mut pkg, field, val);
                }
            }
            Ok(Event::End(_)) => current_meta = None,
            Ok(Event::Eof) => break,
            Err(e) => return Err(EpubError::NoPackage(e.to_string())),
            _ => {}
        }
        buf.clear();
    }
    pkg.ncx_href = resolve_ncx_href(&pkg, toc_id.as_deref());
    if pkg.spine.is_empty() {
        return Err(EpubError::NoPackage("OPF spine is empty".to_owned()));
    }
    Ok(pkg)
}

/// 填充元数据字段（仅在为空时写入首条有效值）。
fn assign_meta_field(pkg: &mut OpfPackage, field: &str, value: String) {
    if value.is_empty() {
        return;
    }
    match field {
        "title" if pkg.title.is_empty() => pkg.title = value,
        "creator" if pkg.creator.is_empty() => pkg.creator = value,
        "language" if pkg.language.is_empty() => pkg.language = value,
        _ => {}
    }
}

/// 记录一条 `<item>` 到 manifest。
fn push_manifest_item(e: &BytesStart<'_>, pkg: &mut OpfPackage) {
    let Some(id) = attr_value(e, "id") else {
        return;
    };
    let Some(href) = attr_value(e, "href") else {
        return;
    };
    let media_type = attr_value(e, "media-type").unwrap_or_default();
    pkg.manifest.insert(
        id.clone(),
        ManifestItem {
            id,
            href,
            media_type,
        },
    );
}

/// 记录一条 `<itemref>` 到 spine。
fn push_spine_item(e: &BytesStart<'_>, pkg: &mut OpfPackage) {
    let Some(idref) = attr_value(e, "idref") else {
        return;
    };
    let linear = attr_value(e, "linear").as_deref() != Some("no");
    pkg.spine.push(SpineItem { idref, linear });
}

/// 根据 spine `toc` 属性或 MIME 类型查找 NCX 路径。
fn resolve_ncx_href(pkg: &OpfPackage, toc_id: Option<&str>) -> Option<String> {
    if let Some(id) = toc_id
        && let Some(item) = pkg.manifest.get(id)
    {
        return Some(item.href.clone());
    }
    pkg.manifest
        .values()
        .find(|m| m.media_type == "application/x-dtbncx+xml")
        .map(|m| m.href.clone())
}

/// 相对基准路径解析 href 并拒绝越出归档根目录。
pub fn resolve_href(base_path: &str, href: &str) -> Result<String, EpubError> {
    let clean = href.split('#').next().unwrap_or("").trim();
    if clean.is_empty() {
        return Ok(String::new());
    }
    let decoded = percent_decode(clean);
    if decoded.starts_with('/') || decoded.starts_with('\\') || decoded.contains(':') {
        return Err(EpubError::UnsafePath(href.to_owned()));
    }
    let mut stack: Vec<String> = base_path
        .replace('\\', "/")
        .split('/')
        .map(str::to_owned)
        .collect();
    stack.pop();
    stack.retain(|s| !s.is_empty());

    for seg in decoded.replace('\\', "/").split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return Err(EpubError::UnsafePath(href.to_owned()));
            }
        } else {
            stack.push(seg.to_owned());
        }
    }
    sanitize_zip_entry_name(&stack.join("/"))
}

/// 解析 NCX 目录树。
pub fn parse_ncx_toc(ncx_xml: &str, ncx_path: &str) -> Result<Vec<OutlineNode>, EpubError> {
    let mut reader = Reader::from_str(ncx_xml);
    let mut stack: Vec<OutlineNode> = Vec::new();
    let mut roots: Vec<OutlineNode> = Vec::new();
    let mut in_text = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "navPoint" {
                    stack.push(OutlineNode {
                        title: String::new(),
                        page: None,
                        href: String::new(),
                        children: Vec::new(),
                    });
                } else if name == "text" {
                    in_text = true;
                } else if name == "content" {
                    apply_ncx_content(&e, ncx_path, &mut stack)?;
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == "content" => {
                apply_ncx_content(&e, ncx_path, &mut stack)?;
            }
            Ok(Event::Text(t)) if in_text => {
                if let Some(top) = stack.last_mut() {
                    top.title
                        .push_str(crate::xhtml::decode_html_entities(t.as_ref()).trim());
                }
            }
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "text" {
                    in_text = false;
                } else if name == "navPoint"
                    && let Some(done) = stack.pop()
                {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(done);
                    } else {
                        roots.push(done);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(EpubError::Parse(e.to_string())),
            _ => {}
        }
        buf.clear();
    }
    Ok(roots)
}

/// 将 `<content src="..."/>` 绑定到当前 `navPoint`。
fn apply_ncx_content(
    e: &BytesStart<'_>,
    ncx_path: &str,
    stack: &mut [OutlineNode],
) -> Result<(), EpubError> {
    if let (Some(src), Some(top)) = (attr_value(e, "src"), stack.last_mut()) {
        top.href = resolve_href(ncx_path, &src)?;
    }
    Ok(())
}

/// 读取 XML 元素指定属性值。
fn attr_value(e: &BytesStart<'_>, key: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let name = local_name(attr.key.as_ref());
        if name.eq_ignore_ascii_case(key) {
            return Some(attr.value.into_owned());
        }
    }
    None
}

/// 剥离 XML 命名空间前缀。
fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_owned()
}

/// 解码 URL 百分号编码。
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
