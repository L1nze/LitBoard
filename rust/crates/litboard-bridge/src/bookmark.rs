//! 扩展收藏的题录补缺和来源标记。

use crate::models::{BridgeSaveRequest, clean_doi};
use litboard_protocol::PaperSnapshot;
use serde_json::{Value, json};

const PREVIEW: &str = "abstractPreview";
const TRANSLATOR_ERROR: &str = "translatorError";

/// 记录与入库摘要精确一致的采集预览。
pub(super) fn source_meta(req: &BridgeSaveRequest) -> Value {
    match request_preview(req).filter(|s| !req.abstract_from_article && *s == req.abstract_text) {
        Some(text) => json!({ PREVIEW: text }),
        None => json!({}),
    }
}

/// 保留扩展报告的有界采集错误。
pub(super) fn bibtex_extra(req: &BridgeSaveRequest) -> Value {
    if req.translator_error.trim().is_empty() { return json!({}); }
    json!({ TRANSLATOR_ERROR: req.translator_error.chars().take(300).collect::<String>() })
}

/// 仅提取扩展协议认可的有界预览字段。
fn request_preview(req: &BridgeSaveRequest) -> Option<&str> {
    req.source_meta.get(PREVIEW).and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().take(2001).count() <= 2000)
}

/// 开放获取链接只接受网页协议。
pub(super) fn oa_url(url: &str) -> &str {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else { return ""; };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if url.len() <= 2000 && !authority.is_empty() && !authority.contains('@')
        && !url.contains(char::is_whitespace)
        && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) { url } else { "" }
}

/// 仅准确 DOI 命中的题录可补缺。
pub fn matches_doi(paper: &PaperSnapshot, doi: &str) -> bool {
    let doi = clean_doi(doi);
    !doi.is_empty() && clean_doi(&paper.doi).eq_ignore_ascii_case(&doi)
}

/// 按 DOI 补缺，保留手工字段及已有创作者角色。
pub fn merge_bookmark(paper: &mut PaperSnapshot, req: &BridgeSaveRequest) -> bool {
    if !matches_doi(paper, &req.doi) { return false; }
    let mut changed = merge_abstract(paper, req);
    changed |= merge_publication(paper, req);
    if paper.authors.iter().all(|a| a.trim().is_empty()) {
        let authors = req.authors.iter().map(|a| a.trim()).filter(|a| !a.is_empty());
        let names = authors.map(str::to_owned).collect::<Vec<_>>();
        if !names.is_empty() { paper.authors = names; changed = true; }
    }
    if paper.venue.trim().is_empty() || cnki_polluted_venue(paper, req) {
        changed |= set_if_different(&mut paper.venue, req.venue.trim());
    }
    if let Some(error) = bibtex_extra(req).get(TRANSLATOR_ERROR).and_then(Value::as_str)
        && !paper.bibtex_extra.contains_key(TRANSLATOR_ERROR) {
        paper.bibtex_extra.insert(TRANSLATOR_ERROR.into(), error.into());
        changed = true;
    }
    changed
}

/// 补空出版字段，避免用日期改写已有年份。
fn merge_publication(paper: &mut PaperSnapshot, req: &BridgeSaveRequest) -> bool {
    let mut changed = false;
    if paper.year.is_none() && paper.date.trim().is_empty() {
        paper.year = req.year;
        changed |= req.year.is_some() | set_if_different(&mut paper.date, req.date.trim());
    }
    for (field, incoming) in [
        (&mut paper.url, req.url.as_str()), (&mut paper.oa_url, oa_url(&req.oa_url)),
        (&mut paper.volume, &req.volume), (&mut paper.issue, &req.issue),
        (&mut paper.pages, &req.pages), (&mut paper.issn, &req.issn),
        (&mut paper.publisher, &req.publisher), (&mut paper.isbn, &req.isbn),
        (&mut paper.language, &req.language), (&mut paper.source_type, &req.source_type),
    ] {
        if field.trim().is_empty() { changed |= set_if_different(field, incoming.trim()); }
    }
    if paper.entry_type.trim().is_empty() || paper.entry_type == "misc" {
        changed |= set_if_different(&mut paper.entry_type, req.entry_type.trim());
    }
    if paper.title.trim().is_empty() || paper.title == paper.doi {
        changed |= set_if_different(&mut paper.title, req.title.trim());
    }
    changed
}

/// 识别两种已知的知网刊名尾缀污染。
fn cnki_polluted_venue(paper: &PaperSnapshot, req: &BridgeSaveRequest) -> bool {
    let venue = req.venue.trim();
    if req.source_type != "translator:cnki" || venue.is_empty() { return false; }
    paper.venue.strip_suffix('第') == Some(venue)
        || paper.venue.split_once("查看该刊数据库收录来源").is_some_and(|(prefix, _)| {
            prefix.trim_end().trim_end_matches(['·', '•', ',', '，', '.', '．']).trim_end() == venue
        })
}

/// 只替换空摘要或可信匹配的采集预览。
fn merge_abstract(paper: &mut PaperSnapshot, req: &BridgeSaveRequest) -> bool {
    let old = paper.abstract_text.as_str();
    let empty = old.trim().is_empty();
    let may_mark = empty || clipped(old);
    let preview = request_preview(req);
    let known = paper.source_meta.get(PREVIEW).and_then(Value::as_str) == Some(old);
    let next = req.abstract_text.as_str();
    let completes = req.abstract_from_article && !next.trim().is_empty() && !clipped(next)
        && (known || preview == Some(old) || completes_clipped_prefix(old, next));
    let mut changed = (empty || completes) && set_if_different(&mut paper.abstract_text, next);
    if changed || (known && completes) {
        changed |= paper.source_meta.remove(PREVIEW).is_some();
    }
    if may_mark && !req.abstract_from_article
        && let Some(text) = preview.filter(|s| *s == paper.abstract_text)
        && paper.source_meta.get(PREVIEW).and_then(Value::as_str) != Some(text) {
        paper.source_meta.insert(PREVIEW.into(), Value::String(text.into()));
        changed = true;
    }
    changed
}

/// 只有当前摘要仍带截断结尾才识别旧前缀。
fn completes_clipped_prefix(old: &str, next: &str) -> bool {
    if !clipped(old) { return false; }
    let prefix = old.trim_end().trim_end_matches(['…', '.']).split_whitespace().collect::<Vec<_>>().join(" ");
    let next = next.split_whitespace().collect::<Vec<_>>().join(" ");
    prefix.chars().count() >= 8 && next.len() > prefix.len() && next.starts_with(&prefix)
}

/// 检查常见的摘要截断尾缀。
fn clipped(text: &str) -> bool {
    let text = text.trim_end();
    text.ends_with('…') || text.ends_with("...")
}

/// 仅复制非空且不同的值。
fn set_if_different(field: &mut String, next: &str) -> bool {
    if next.trim().is_empty() || field == next { return false; }
    *field = next.into();
    true
}
