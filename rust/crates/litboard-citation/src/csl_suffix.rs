//! 按书目次序校准处理器显式生成的同年后缀。

use crate::csl_document::{CslCite, EntryMap};
use hayagriva::citationberg::{IndependentStyle, Text, json::{FixedDateRange, Value}};
use hayagriva::{ElemChild, ElemMeta, Rendered};
use std::collections::HashMap;

const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

/// 识别按书目次序使用显式后缀的内置样式。
pub(super) fn needs_order(style: &IndependentStyle) -> bool {
    matches!(style.info.id.rsplit('/').next(), Some("apa" | "chicago-author-date"))
}

/// 标记后缀边界以便与题录正文区分。
pub(super) fn mark(text: &mut Text) {
    text.affixes.prefix.get_or_insert_with(String::new).push(OPEN);
    text.affixes.suffix.get_or_insert_with(String::new).insert(0, CLOSE);
}

/// 使用书目排序校准同作者同年条目的显式后缀。
pub(super) fn reorder(rendered: &mut Rendered, clusters: &[Vec<CslCite<'_>>], entries: &EntryMap<'_>) {
    let Some(bib) = &mut rendered.bibliography else { return };
    let ordered = suffixes(&bib.items, entries);
    for item in &mut bib.items {
        let suffix = ordered.get(item.key.as_str()).map(String::as_str);
        replace_in(&mut item.content.0, suffix);
        if let Some(first) = &mut item.first_field {
            replace_in(std::slice::from_mut(first), suffix);
        }
    }
    for (cluster, rendered) in clusters.iter().zip(&mut rendered.citations) {
        for child in &mut rendered.citation.0 {
            if let ElemChild::Elem(elem) = child
                && let Some(ElemMeta::Entry(idx)) = elem.meta
                && let Some(cite) = cluster.get(idx)
            {
                let suffix = ordered.get(cite.paper.id.as_str()).map(String::as_str);
                replace_in(&mut elem.children.0, suffix);
            }
        }
    }
}

/// 仅重排引擎已分配完整后缀集合的组。
fn suffixes<'a>(items: &[hayagriva::BibliographyItem], entries: &'a EntryMap<'_>) -> HashMap<&'a str, String> {
    let mut groups: HashMap<_, Vec<_>> = HashMap::new();
    for item in items {
        let Some((&key, (entry, _))) = entries.get_key_value(item.key.as_str()) else { continue };
        let Some(author) = entry.0.get("author") else { continue };
        let Some(Value::Date(date)) = entry.0.get("issued") else { continue };
        let Ok(date) = FixedDateRange::try_from(date.clone()) else { continue };
        let Some(suffix) = find_suffix(&item.content.0).or_else(|| find_suffix(item.first_field.as_slice())) else { continue };
        groups.entry((author, date.start.year)).or_default().push((key, suffix));
    }
    let mut result = HashMap::new();
    for members in groups.into_values() {
        let mut sorted: Vec<_> = members.iter().map(|(_, suffix)| *suffix).collect();
        sorted.sort_unstable_by_key(|suffix| (suffix.len(), *suffix));
        if sorted.len() < 2 || sorted.first() != Some(&"a") || sorted.windows(2).any(|pair| pair[0] == pair[1]) {
            continue;
        }
        result.extend(members.iter().zip(sorted).map(|((id, _), suffix)| (*id, suffix.to_owned())));
    }
    result
}

/// 从格式化节点读取引擎产生的后缀字母。
fn find_suffix(nodes: &[ElemChild]) -> Option<&str> {
    nodes.iter().find_map(|node| match node {
        ElemChild::Text(t) => marked(&t.text).map(|(_, value, _)| value),
        ElemChild::Elem(e) => find_suffix(&e.children.0),
        _ => None,
    })
}

/// 拆出后缀内部字母并保留两侧文字。
fn marked(text: &str) -> Option<(&str, &str, &str)> {
    let (prefix, rest) = text.split_once(OPEN)?;
    let (value, suffix) = rest.split_once(CLOSE)?;
    (!value.is_empty() && value.bytes().all(|b| b.is_ascii_alphabetic())).then_some((prefix, value, suffix))
}

/// 用同一个映射修正参考文献和所有文内引文。
fn replace_in(nodes: &mut [ElemChild], replacement: Option<&str>) {
    for node in nodes {
        match node {
            ElemChild::Elem(e) => replace_in(&mut e.children.0, replacement),
            ElemChild::Text(t) if let Some((prefix, value, suffix)) = marked(&t.text) => {
                t.text = format!("{prefix}{}{suffix}", replacement.unwrap_or(value));
            }
            _ => {}
        }
    }
}
