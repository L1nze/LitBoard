//! XLSX 单元格与共享字符串解析。

use super::{OfficeText, Package, invalid, next_event, numbered_parts, plain_node, read_xml};
use crate::error::AgentError;
use litboard_net::CancelToken;
use quick_xml::{Reader, XmlVersion, events::{BytesStart, Event}};

const MAX_SHARED_STRINGS: usize = 100_000;

/// 按工作表顺序提取正文和单元格位置。
pub(super) fn extract(package: &mut Package<'_>, out: &mut OfficeText, cancel: &CancelToken) -> Result<(), AgentError> {
    let shared = if package.file_names().any(|name| name.is_ok_and(|name| name == "xl/sharedStrings.xml")) {
        shared_strings(&read_xml(package, "xl/sharedStrings.xml", cancel)?, cancel)?
    } else { Vec::new() };
    for (number, path) in numbered_parts(package, "xl/worksheets/sheet")? {
        out.push(&format!("\n【工作表 {number}】\n"));
        worksheet(&read_xml(package, &path, cancel)?, &shared, out, cancel)?;
        if out.truncated { break; }
    }
    Ok(())
}

/// 解析共享字符串及其富文本运行段。
fn shared_strings(xml: &str, cancel: &CancelToken) -> Result<Vec<String>, AgentError> {
    let mut reader = Reader::from_str(xml);
    let mut strings = Vec::new();
    loop {
        match next_event(&mut reader, cancel)? {
            Event::Start(tag) if tag.local_name().as_ref() == "si" => strings.push(cell_text(&mut reader, &tag, cancel)?),
            Event::Empty(tag) if tag.local_name().as_ref() == "si" => strings.push(String::new()),
            Event::Eof => return Ok(strings),
            _ => {},
        }
        if strings.len() > MAX_SHARED_STRINGS { return Err(invalid("共享字符串数量超过上限")); }
    }
}

/// 读取缓存值或内联文字，保留行分隔。
fn worksheet(xml: &str, strings: &[String], out: &mut OfficeText, cancel: &CancelToken) -> Result<(), AgentError> {
    let mut reader = Reader::from_str(xml);
    while !out.truncated {
        match next_event(&mut reader, cancel)? {
            Event::Start(tag) if tag.local_name().as_ref() == "c" => {
                let (cell, kind) = cell_attributes(&tag)?;
                let text = cell_text(&mut reader, &tag, cancel)?;
                let text = if kind == "s" {
                    text.trim().parse::<usize>().ok().and_then(|n| strings.get(n)).map_or("", String::as_str)
                } else { &text };
                if !cell.is_empty() { out.push(&cell); out.push("="); }
                out.push(text);
                out.push("\t");
            }
            Event::End(tag) if tag.local_name().as_ref() == "row" => out.push("\n"),
            Event::Eof => break,
            _ => {},
        }
    }
    Ok(())
}

/// 读取单元格地址和储存类型。
fn cell_attributes(tag: &BytesStart<'_>) -> Result<(String, String), AgentError> {
    let mut cell = String::new();
    let mut kind = String::new();
    for attr in tag.attributes() {
        let attr = attr.map_err(|_| invalid("单元格属性无效"))?;
        let target = match attr.key.as_ref() { "r" => &mut cell, "t" => &mut kind, _ => continue };
        let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(|_| invalid("单元格属性无法解码"))?;
        if value.len() > 32 { return Err(invalid("单元格属性超过大小上限")); }
        *target = value.into_owned();
    }
    Ok((cell, kind))
}

/// 提取真实展示值，忽略公式和注音标记。
fn cell_text(reader: &mut Reader<&[u8]>, container: &BytesStart<'_>, cancel: &CancelToken) -> Result<String, AgentError> {
    let mut text = String::new();
    loop {
        match next_event(reader, cancel)? {
            Event::Start(tag) if matches!(tag.local_name().as_ref(), "v" | "t") => text.push_str(&plain_node(reader, &tag)?),
            Event::Start(tag) if tag.local_name().as_ref() == "rPh" => {
                reader.read_to_end(tag.name()).map_err(|_| invalid("注音标记缺少结束标签"))?;
            }
            Event::End(tag) if tag.name() == container.name() => return Ok(text),
            Event::Eof => return Err(invalid("工作表缺少结束标签")),
            _ => {},
        }
    }
}
