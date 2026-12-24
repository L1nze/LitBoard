//! 解析旧版 Foliate CFI 的 XHTML 节点路径和 UTF-16 偏移。

use crate::EpubChapter;
use crate::xhtml::{decode_html_entities, extract_text_nodes};
use quick_xml::{Reader, events::{BytesStart, Event}};

#[derive(PartialEq, Eq)]
struct Step {
    number: usize,
    id: Option<String>,
}

/// 解析旧版单点或相对范围路径。
pub(super) fn offsets(chapter: &EpubChapter, local: &str) -> Option<(usize, usize)> {
    match local.split(',').collect::<Vec<_>>().as_slice() {
        [point] => {
            let (path, start) = parse_point(point)?;
            let start = resolve_point(chapter, &path, start)?;
            Some((start, start))
        }
        [base, start, end] => {
            let (base, zero) = parse_point(base)?;
            if zero != 0 { return None; }
            let start = relative_point(chapter, &base, start)?;
            let end = relative_point(chapter, &base, end)?;
            (end >= start).then_some((start, end))
        }
        _ => None,
    }
}

/// 拼接范围的公共路径和端点。
fn relative_point(chapter: &EpubChapter, base: &[Step], relative: &str) -> Option<usize> {
    let (tail, offset) = parse_point(relative)?;
    let path = base.iter().chain(&tail).collect::<Vec<_>>();
    locate(chapter, &path, offset)
}

/// 定位完整路径上的字符。
fn resolve_point(chapter: &EpubChapter, path: &[Step], offset: usize) -> Option<usize> {
    locate(chapter, &path.iter().collect::<Vec<_>>(), offset)
}

/// 读取节点步长、标识断言和文本偏移。
fn parse_point(point: &str) -> Option<(Vec<Step>, usize)> {
    let (path, offset) = if let Some((path, offset)) = point.split_once(':') {
        let number = offset.split_once('[').map_or(offset, |(number, _)| number);
        (path, number.parse().ok()?)
    } else { (point, 0) };
    let path = path.strip_prefix('/')?.split('/').map(parse_step).collect::<Option<Vec<_>>>()?;
    Some((path, offset))
}

/// 读取一个节点步长及可选断言。
fn parse_step(value: &str) -> Option<Step> {
    let (number, id) = if let Some((n, id)) = value.split_once('[') {
        (n, Some(id.strip_suffix(']')?.to_owned()))
    } else { (value, None) };
    let number = number.parse().ok()?;
    (number > 0).then_some(Step { number, id })
}

struct Element {
    step: Step,
    children: usize,
    hidden: bool,
}

/// 按 DOM 子元素顺序读取路径位置。
fn locate(chapter: &EpubChapter, path: &[&Step], offset: usize) -> Option<usize> {
    let mut reader = Reader::from_str(&chapter.xhtml);
    reader.config_mut().expand_empty_elements = true;
    let mut elements = Vec::<Element>::new();
    let mut text = None;
    loop {
        let before = reader.buffer_position() as usize;
        let event = reader.read_event().ok()?;
        if matches!(event, Event::Text(_) | Event::GeneralRef(_)) {
            text.get_or_insert(before);
            continue;
        }
        if let Some(start) = text.take()
            && matches_path(&elements, path, true) {
            return text_offset(&chapter.xhtml, start, before, offset);
        }
        match event {
            Event::Start(tag) => {
                if let Some(node) = push_element(&mut elements, &tag) { elements.push(node); }
                if offset == 0 && matches_path(&elements, path, false) {
                    return element_offset(chapter, reader.buffer_position() as usize);
                }
            }
            Event::End(_) => { elements.pop(); }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// 文档根元素不计入局部路径。
fn push_element(elements: &mut [Element], tag: &BytesStart<'_>) -> Option<Element> {
    if elements.is_empty() {
        return Some(Element { step: Step { number: 0, id: None }, children: 0, hidden: false });
    }
    let parent = elements.last_mut()?;
    parent.children += 1;
    let id = tag.try_get_attribute("id").ok().flatten().map(|a| decode_html_entities(&a.value));
    let hidden = parent.hidden || matches!(tag.local_name().as_ref(), "head" | "script" | "style" | "svg");
    Some(Element { step: Step { number: parent.children * 2, id }, children: 0, hidden })
}

/// 匹配可见元素及文本节点步长。
fn matches_path(elements: &[Element], path: &[&Step], text: bool) -> bool {
    let Some(parent) = elements.last() else { return false };
    if parent.hidden || elements.len() - 1 + usize::from(text) != path.len() { return false; }
    if text && path.last().is_none_or(|s| s.number != parent.children * 2 + 1) { return false; }
    elements.iter().skip(1).zip(path).all(|(e, s)| {
        e.step.number == s.number && s.id.as_ref().is_none_or(|id| e.step.id.as_ref() == Some(id))
    })
}

/// 元素锚进入其第一个可读文本位置。
fn element_offset(chapter: &EpubChapter, start: usize) -> Option<usize> {
    let prefix = prefix_len(&chapter.xhtml, start);
    let total = chapter.text_nodes.iter().map(|n| n.data.chars().count()).sum::<usize>();
    (prefix < total).then_some(prefix)
}

/// 将 UTF-16 代码单元换算为正文字符偏移。
fn text_offset(xml: &str, start: usize, end: usize, offset: usize) -> Option<usize> {
    let text = decode_html_entities(&xml[start..end]);
    if text.trim().is_empty() { return (offset <= text.encode_utf16().count()).then(|| prefix_len(xml, start)); }
    let mut units = 0;
    let mut chars = 0;
    for c in text.chars() {
        if units >= offset { break; }
        units += c.len_utf16();
        chars += 1;
    }
    (units == offset).then(|| prefix_len(xml, start) + chars)
}

/// 使用正文提取规则计算节点前字符数。
fn prefix_len(xml: &str, end: usize) -> usize {
    extract_text_nodes(&xml[..end]).iter().map(|n| n.data.chars().count()).sum()
}
