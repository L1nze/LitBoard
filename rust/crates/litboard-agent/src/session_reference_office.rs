//! 只在内存解析限幅的 OOXML 正文、工作表和幻灯片。

use super::MAX_CHARS;
use crate::error::AgentError;
use litboard_net::CancelToken;
use quick_xml::{Reader, escape::unescape, events::{BytesStart, Event}};
use std::io::{Cursor, Read};
use zip::ZipArchive;

#[path = "session_reference_sheet.rs"]
mod sheet;

const MAX_ENTRIES: usize = 2048;
const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 64 * 1024 * 1024;

pub(super) type Package<'a> = ZipArchive<Cursor<&'a [u8]>>;

#[derive(Default)]
pub(super) struct OfficeText {
    pub text: String,
    chars: usize,
    pub truncated: bool,
}

impl OfficeText {
    /// 避免重复引用扩大工作表正文。
    pub(super) fn push(&mut self, text: &str) {
        let take = MAX_CHARS.saturating_sub(self.chars);
        let mut chars = text.char_indices();
        if let Some((end, _)) = chars.nth(take) {
            self.text.push_str(&text[..end]);
            self.chars = MAX_CHARS;
            self.truncated = true;
        } else {
            self.text.push_str(text);
            self.chars += text.chars().count();
        }
    }
}

/// 按 Office 类型提取正文，不展开包内图片。
pub(super) fn extract(bytes: &[u8], ext: &str, cancel: &CancelToken) -> Result<OfficeText, AgentError> {
    let mut package = open_package(bytes, cancel)?;
    let mut out = OfficeText::default();
    match ext {
        "docx" => prose(&read_xml(&mut package, "word/document.xml", cancel)?, &mut out, cancel)?,
        "xlsx" => sheet::extract(&mut package, &mut out, cancel)?,
        "pptx" => {
            for (n, path) in numbered_parts(&package, "ppt/slides/slide")? {
                cancel.check()?;
                out.push(&format!("\n【幻灯片 {n}】\n"));
                prose(&read_xml(&mut package, &path, cancel)?, &mut out, cancel)?;
                if out.truncated { break; }
            }
        }
        _ => return Err(invalid("未知 Office 格式")),
    }
    Ok(out)
}

/// 校验格式、入口路径和声明解压总量。
fn open_package<'a>(bytes: &'a [u8], cancel: &CancelToken) -> Result<Package<'a>, AgentError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid("无效 ZIP 包"))?;
    if archive.len() > MAX_ENTRIES { return Err(invalid("ZIP 入口太多")); }
    let mut expanded = 0u64;
    for index in 0..archive.len() {
        cancel.check()?;
        let item = archive.by_index_raw(index).map_err(|_| invalid("无效 ZIP 入口"))?;
        let name = item.name().map_err(|_| invalid("ZIP 入口名称无效"))?;
        if name.starts_with('/') || name.contains(['\\', '\0', ':']) || name.split('/').any(|p| p == "..")
            || item.enclosed_name().is_none() || item.is_symlink() || item.encrypted() {
            return Err(invalid("ZIP 入口路径或类型不安全"));
        }
        expanded = expanded.saturating_add(item.size());
        if expanded > MAX_EXPANDED_BYTES { return Err(invalid("ZIP 解压总量超过上限")); }
    }
    Ok(archive)
}

/// 只解压指定 XML 且检验实际大小。
pub(super) fn read_xml(package: &mut Package<'_>, path: &str, cancel: &CancelToken) -> Result<String, AgentError> {
    cancel.check()?;
    let mut file = package.by_name(path).map_err(|_| invalid("缺少所需 XML 部件或不能解压"))?;
    let declared = file.size();
    if declared > MAX_XML_BYTES || !file.is_file() { return Err(invalid("XML 部件超过大小上限或不是文件")); }
    let mut bytes = Vec::new();
    let mut block = [0; 64 * 1024];
    loop {
        cancel.check()?;
        let n = file.read(&mut block).map_err(|_| invalid("解压或校验 XML 失败"))?;
        if n == 0 { break; }
        if bytes.len() as u64 + n as u64 > declared { return Err(invalid("XML 解压量超过声明大小")); }
        bytes.extend_from_slice(&block[..n]);
    }
    if bytes.len() as u64 != declared { return Err(invalid("XML 解压量与声明大小不符")); }
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) { bytes.drain(..3); }
    let xml = String::from_utf8(bytes).map_err(|_| invalid("XML 不是 UTF-8"))?;
    let root = if path == "word/document.xml" { "document" } else if path.ends_with("sharedStrings.xml") { "sst" }
        else if path.starts_with("xl/") { "worksheet" } else { "sld" };
    check_part(&xml, root, cancel)?;
    Ok(xml)
}

/// 拒绝多根、错误根及未闭合的文档部件。
fn check_part(xml: &str, root: &str, cancel: &CancelToken) -> Result<(), AgentError> {
    let mut reader = Reader::from_str(xml);
    let (mut depth, mut seen) = (0usize, false);
    loop {
        let event = next_event(&mut reader, cancel)?;
        if let Event::Start(tag) | Event::Empty(tag) = &event && depth == 0 {
            if seen || tag.local_name().as_ref() != root { return Err(invalid("XML 根元素错误")); }
            seen = true;
        }
        match event {
            Event::Start(_) if depth == 128 => return Err(invalid("XML 嵌套超过上限")),
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.checked_sub(1).ok_or_else(|| invalid("XML 结束标签错误"))?,
            Event::Text(text) if depth == 0 && !text.as_ref().trim().is_empty() => return Err(invalid("XML 根外包含正文")),
            Event::GeneralRef(_) | Event::CData(_) if depth == 0 => return Err(invalid("XML 根外包含正文")),
            Event::Eof if depth == 0 && seen => return Ok(()),
            Event::Eof => return Err(invalid("XML 根元素缺失或未闭合")),
            _ => {},
        }
    }
}

/// 仅选择正文部件并按编号排序。
pub(super) fn numbered_parts(package: &Package<'_>, prefix: &str) -> Result<Vec<(usize, String)>, AgentError> {
    let mut parts = package.file_names().filter_map(|path| {
        let path = path.ok()?;
        let number = path.strip_prefix(prefix)?.strip_suffix(".xml")?.parse::<usize>().ok()?;
        Some((number, path.into_owned()))
    }).collect::<Vec<_>>();
    if parts.is_empty() { return Err(invalid("缺少正文部件")); }
    parts.sort_unstable();
    Ok(parts)
}

/// 提取段落和文本节点，省略字段、图像以及说明。
fn prose(xml: &str, out: &mut OfficeText, cancel: &CancelToken) -> Result<(), AgentError> {
    let mut reader = Reader::from_str(xml);
    while !out.truncated {
        match next_event(&mut reader, cancel)? {
            Event::Start(tag) if matches!(tag.name().as_ref(), "w:t" | "a:t") => out.push(&plain_node(&mut reader, &tag)?),
            Event::End(tag) if matches!(tag.name().as_ref(), "w:p" | "a:p") => out.push("\n"),
            Event::Empty(tag) if tag.name().as_ref() == "w:tab" => out.push("\t"),
            Event::Empty(tag) if matches!(tag.name().as_ref(), "w:br" | "a:br") => out.push("\n"),
            Event::Eof => break,
            _ => {},
        }
    }
    Ok(())
}

/// 限制 XML 事件并拒绝 DTD。
pub(super) fn next_event<'a>(reader: &mut Reader<&'a [u8]>, cancel: &CancelToken) -> Result<Event<'a>, AgentError> {
    cancel.check()?;
    let event = reader.read_event().map_err(|_| invalid("XML 结构错误"))?;
    if matches!(event, Event::DocType(_)) { return Err(invalid("XML 不接受 DTD")); }
    Ok(event)
}

/// 解码文本节点中的标准 XML 实体。
pub(super) fn plain_node(reader: &mut Reader<&[u8]>, tag: &BytesStart<'_>) -> Result<String, AgentError> {
    let text = reader.read_text(tag.name()).map_err(|_| invalid("缺少文本节点的结束标签"))?;
    if let Some(cdata) = text.strip_prefix("<![CDATA[").and_then(|body| body.strip_suffix("]]>")) { return Ok(cdata.into()); }
    if text.contains('<') { return Err(invalid("文本节点内存在无效标记")); }
    unescape(&text).map(|s| s.into_owned()).map_err(|_| invalid("XML 实体无效"))
}

/// 归一化 OOXML 错误且省略文件路径。
pub(super) fn invalid(message: &str) -> AgentError {
    AgentError::InvalidInput(format!("无法读取 Office 参考文件：{message}"))
}
