//! BibTeX 解析与导出（对齐 `js/bibtex.js`）。

use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_types::PaperId;
use std::collections::BTreeMap;

/// 解析 BibTeX 文本为规范化文献列表。
pub fn parse_bibtex(input: &str) -> Vec<PaperSnapshot> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }
        if let Some((paper, next)) = parse_single_entry(input, i, out.len()) {
            out.push(paper);
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// 解析单个 `@type{key, field = {value}, ...}` 条目。
fn parse_single_entry(input: &str, start: usize, seq: usize) -> Option<(PaperSnapshot, usize)> {
    let rest = &input[start + 1..];
    let brace = rest.find('{')?;
    let entry_type = rest[..brace].trim().to_ascii_lowercase();
    if matches!(entry_type.as_str(), "comment" | "preamble" | "string") {
        return None;
    }
    let body_start = start + 1 + brace + 1;
    let body_end = find_matching_brace(input, body_start)?;
    let body = &input[body_start..body_end];
    let (key, fields_str) = body.split_once(',').unwrap_or((body, ""));
    let fields = parse_bib_fields(fields_str);
    let paper = paper_from_bib(&entry_type, key.trim(), &fields, seq);
    Some((paper, body_end + 1))
}

/// 找到与条目起始 `{` 匹配的 `}` 字节位置。
fn find_matching_brace(input: &str, start: usize) -> Option<usize> {
    let mut depth = 1_usize;
    for (offset, ch) in input[start..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// 提取 BibTeX 字段键值对。
fn parse_bib_fields(body: &str) -> BTreeMap<String, String> {
    let (mut map, mut rest) = (BTreeMap::new(), body.trim());
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let name = rest[..eq].trim().trim_start_matches(',').trim().to_ascii_lowercase();
        let after = rest[eq + 1..].trim_start();
        let (val, next_rest) = read_bib_value(after);
        if !name.is_empty() && !val.is_empty() {
            map.insert(name, val);
        }
        rest = next_rest.trim_start_matches(',').trim_start();
    }
    map
}

/// 读取花括号、双引号或裸值形态的 BibTeX 字段值。
fn read_bib_value(input: &str) -> (String, &str) {
    if let Some(after) = input.strip_prefix('{') {
        let mut depth = 1_usize;
        for (i, ch) in after.char_indices() {
            if ch == '{' { depth += 1; }
            else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return (after[..i].trim().to_owned(), &after[i + 1..]);
                }
            }
        }
        return (after.trim().to_owned(), "");
    }
    if let Some(after) = input.strip_prefix('"') && let Some(end) = after.find('"') {
        return (after[..end].trim().to_owned(), &after[end + 1..]);
    }
    let end = input.find(',').unwrap_or(input.len());
    (input[..end].trim().to_owned(), &input[end..])
}

/// 将 BibTeX 字段映射为规范化 `PaperSnapshot`。
fn paper_from_bib(entry_type: &str, key: &str, f: &BTreeMap<String, String>, seq: usize) -> PaperSnapshot {
    let id = PaperId::new(format!("p_bib_{}", seq + 1)).expect("bib id");
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
    paper.key = key.to_owned();
    paper.entry_type = entry_type.to_owned();
    paper.title = f.get("title").cloned().unwrap_or_default();
    paper.authors = f.get("author").map(|a| a.split(" and ").map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    paper.year = f.get("year").and_then(|y| y.parse::<i64>().ok());
    paper.venue = f.get("journal").or_else(|| f.get("booktitle")).cloned().unwrap_or_default();
    paper.volume = f.get("volume").cloned().unwrap_or_default();
    paper.issue = f.get("number").cloned().unwrap_or_default();
    paper.pages = f.get("pages").cloned().unwrap_or_default();
    paper.publisher = f.get("publisher").cloned().unwrap_or_default();
    paper.doi = f.get("doi").cloned().unwrap_or_default();
    paper.url = f.get("url").cloned().unwrap_or_default();
    paper.abstract_text = f.get("abstract").cloned().unwrap_or_default();
    normalize_paper(&mut paper);
    paper
}

/// 将文献列表导出为标准 BibTeX 文本。
pub fn export_bibtex(papers: &[PaperSnapshot]) -> String {
    papers.iter().filter(|p| p.deleted_at.is_none()).map(format_single_bib).collect::<Vec<_>>().join("\n\n")
}

/// 格式化单篇文献为 BibTeX 条目。
fn format_single_bib(p: &PaperSnapshot) -> String {
    let mut lines = vec![format!("@{}{{{},", p.entry_type, if p.key.is_empty() { p.id.as_str() } else { &p.key })];
    lines.push(format!("  title = {{{}}},", p.title));
    if !p.authors.is_empty() { lines.push(format!("  author = {{{}}},", p.authors.join(" and "))); }
    if let Some(y) = p.year { lines.push(format!("  year = {{{y}}},")); }
    if !p.venue.is_empty() {
        let field = if p.entry_type == "inproceedings" { "booktitle" } else { "journal" };
        lines.push(format!("  {field} = {{{}}},", p.venue));
    }
    if !p.volume.is_empty() { lines.push(format!("  volume = {{{}}},", p.volume)); }
    if !p.issue.is_empty() { lines.push(format!("  number = {{{}}},", p.issue)); }
    if !p.pages.is_empty() { lines.push(format!("  pages = {{{}}},", p.pages)); }
    if !p.doi.is_empty() { lines.push(format!("  doi = {{{}}},", p.doi)); }
    lines.push("}".to_owned());
    lines.join("\n")
}
