//! 按原始 XML 字节位置替换复杂域的指令文本。

use super::Converter;
use quick_xml::NsReader;
use quick_xml::escape::{escape, unescape};
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use std::ops::Range;

const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

#[derive(Default)]
struct Field {
    instruction: String,
    spans: Vec<Range<usize>>,
    separated: bool,
}

type Change = (Range<usize>, String);

/// 识别 WordprocessingML 命名空间。
fn is_word(ns: ResolveResult<'_>) -> bool {
    matches!(ns, ResolveResult::Bound(uri) if uri.as_ref() == WORD_NS || uri.as_ref() == STRICT_NS)
}

/// 扫描正文或注释部件的完整复杂域。
pub(super) fn convert_story(source: &str, story: usize, converter: &mut Converter<'_>) -> Result<Option<String>, String> {
    let mut reader = NsReader::from_str(source);
    let (mut fields, mut changes) = (Vec::new(), Vec::new());
    let mut found_root = false;
    loop {
        let (ns, event) = reader.read_resolved_event().map_err(|e| e.to_string())?;
        let word = is_word(ns);
        match event {
            Event::DocType(_) => return Err("Word XML 包含不支持的 DTD。".into()),
            Event::Start(tag) | Event::Empty(tag) if !found_root => {
                let expected = ["document", "footnotes", "endnotes"];
                if !word || tag.local_name().as_ref() != expected[story] { return Err("Word XML 根元素无效。".into()); }
                found_root = true;
            }
            Event::Empty(tag) | Event::Start(tag) if word && tag.local_name().as_ref() == "fldChar" => {
                track_field(&reader, &tag, &mut fields, &mut changes, converter)?;
            }
            Event::Start(tag) if word && tag.local_name().as_ref() == "instrText" => {
                if let Some(field) = fields.last_mut().filter(|f| !f.separated) {
                    read_instruction(source, &mut reader, &tag, field)?;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !found_root || !fields.is_empty() { return Err("Word XML 包含未闭合的域或缺少根元素。".into()); }
    Ok(apply_changes(source, changes))
}

/// 管理复杂域的嵌套和指令区。
fn track_field(
    reader: &NsReader<&[u8]>, tag: &BytesStart<'_>, fields: &mut Vec<Field>,
    changes: &mut Vec<Change>, converter: &mut Converter<'_>,
) -> Result<(), String> {
    for attr in tag.attributes() {
        let attr = attr.map_err(|e| e.to_string())?;
        let (ns, name) = reader.resolver().resolve_attribute(attr.key);
        if name.as_ref() != "fldCharType" || !is_word(ns) { continue; }
        match attr.value.as_ref() {
            "begin" => fields.push(Field::default()),
            "separate" => {
                if let Some(field) = fields.last_mut() { field.separated = true; }
            }
            "end" => {
                if let Some(field) = fields.pop() { replace_field(field, changes, converter); }
            }
            _ => {}
        }
        break;
    }
    Ok(())
}

/// 保存拆分指令的位置及解码文本。
fn read_instruction(source: &str, reader: &mut NsReader<&[u8]>, tag: &BytesStart<'_>, field: &mut Field) -> Result<(), String> {
    let start = reader.buffer_position() as usize;
    let raw = reader.read_text(tag.name()).map_err(|e| e.to_string())?;
    let end = reader.buffer_position() as usize;
    let close = source[start..end].rfind('<').ok_or("引文指令缺少结束标签。")?;
    let raw = raw.into_inner();
    if raw.contains('<') { return Err("引文指令包含无法无损识别的 XML 结构。".into()); }
    field.instruction.push_str(&unescape(&raw).map_err(|e| e.to_string())?);
    field.spans.push(start..start + close);
    Ok(())
}

/// 改写首段并清除剩余指令分片。
fn replace_field(field: Field, changes: &mut Vec<Change>, converter: &mut Converter<'_>) {
    if let Some(code) = converter.convert(&field.instruction) {
        let mut code = escape(code).into_owned();
        for span in field.spans { changes.push((span, std::mem::take(&mut code))); }
    }
}

/// 按字节位置替换并保留其他内容。
fn apply_changes(source: &str, mut changes: Vec<Change>) -> Option<String> {
    if changes.is_empty() { return None; }
    changes.sort_unstable_by_key(|(span, _)| span.start);
    let mut result = String::with_capacity(source.len());
    let mut pos = 0;
    for (span, replacement) in changes {
        result.push_str(&source[pos..span.start]);
        result.push_str(&replacement);
        pos = span.end;
    }
    result.push_str(&source[pos..]);
    Some(result)
}
