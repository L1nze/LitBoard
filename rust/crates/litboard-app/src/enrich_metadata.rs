//! 统一学术服务返回的题录字段，并保留卷、期、页码和 ISSN。
use super::EnrichedMetadata;
use litboard_research::ResearchWork;
use serde_json::Value;

/// 读取非空的字符串或数值字段。
pub(super) fn field(raw: &Value, paths: &[&str]) -> String {
    paths.iter().filter_map(|key| raw.pointer(key)).find_map(|value| match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }).unwrap_or_default()
}

/// 优先使用明确页码，否则拼接起止页。
fn pages(raw: &Value) -> String {
    let range = field(raw, &["/page", "/journal/pages"]);
    if !range.is_empty() { return range; }
    let first = field(raw, &["/biblio/first_page"]);
    let last = field(raw, &["/biblio/last_page"]);
    if first.is_empty() || last.is_empty() || first == last { first } else { format!("{first}-{last}") }
}

/// 只采用明确标记为出版商的组织。
fn publisher(raw: &Value) -> String {
    let direct = field(raw, &["/publisher"]);
    if !direct.is_empty() { return direct; }
    let host = field(raw, &["/primary_location/source/host_organization"]);
    if host.starts_with("https://openalex.org/P") { field(raw, &["/primary_location/source/host_organization_name"]) }
    else { String::new() }
}

/// 过滤被误填进期刊字段的出版商名与模板占位符。
pub(crate) fn sanitize_venue(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(['.', '。']).trim();
    if trimmed.is_empty() { return String::new(); }
    let lower = trimmed.to_ascii_lowercase();
    const BLOCKED: &[&str] = &[
        "elsevier", "elsevier sci ltd", "elsevier science bv", "elsevier b.v.", "elsevier ltd",
        "springer", "springer berlin heidelberg", "springer international publishing", "springer nature",
        "wiley", "wiley blackwell", "wiley-vch", "john wiley & sons", "taylor & francis", "mdpi",
        "ieee", "ieee computer society", "academic press", "nature publishing group",
        "oxford university press", "cambridge university press", "sage", "sage publications",
        "frontiers", "plos", "iop publishing", "aip publishing", "journal of latex class files",
    ];
    if BLOCKED.contains(&lower.as_str())
        || (lower.len() <= 22 && ["elsevier", "springer", "wiley", "taylor & francis", "mdpi"].iter().any(|p| lower.starts_with(p)))
    {
        return String::new();
    }
    trimmed.to_owned()
}

/// 剥离远端题录中的 JATS/HTML 内联格式标签并规整换行空白。
pub(crate) fn clean_remote_title(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(open) = rest.find('<') {
        stripped.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else { stripped.push_str(&rest[open..]); rest = ""; break; };
        let tag = after[..close].trim().trim_start_matches('/').to_ascii_lowercase();
        let tail = &after[close + 1..];
        if matches!(tag.as_str(), "i" | "b" | "em" | "strong" | "sup" | "sub" | "italic" | "bold" | "scp" | "monospace") {
            let trimmed = tail.trim_start();
            let ws = &tail[..tail.len() - trimmed.len()];
            rest = if ws.contains('\n') && trimmed.starts_with(['-', ',', '.', ';', ':', ')']) { trimmed } else { tail };
        } else {
            stripped.push_str(&rest[open..open + close + 2]);
            rest = tail;
        }
    }
    stripped.push_str(rest);
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 复用调研库解析结果，附加出版信息。
pub(super) fn from_work(w: ResearchWork, raw: &Value, source: &str) -> EnrichedMetadata {
    let url = field(raw, &["/URL", "/url", "/primary_location/landing_page_url"]);
    let oa_url = field(raw, &["/open_access/oa_url", "/best_oa_location/pdf_url", "/openAccessPdf/url"]);
    let raw_title = if w.title.is_empty() { field(raw, &["/display_name"]) } else { w.title };
    EnrichedMetadata {
        title: clean_remote_title(&raw_title),
        authors: w.authors.into_iter().map(|a| a.name).collect(),
        year: w.year.map(i64::from), venue: sanitize_venue(&w.source_name), doi: w.doi,
        abstract_text: w.abstract_text,
        url: if url.is_empty() { w.page_url } else { url },
        citations: ["/is-referenced-by-count", "/cited_by_count", "/citationCount"].iter()
            .find_map(|path| raw.pointer(path).and_then(Value::as_i64)).filter(|n| *n >= 0),
        source: source.to_owned(), citation_source: source.to_owned(),
        volume: field(raw, &["/volume", "/biblio/volume", "/journal/volume"]),
        issue: field(raw, &["/issue", "/biblio/issue", "/journal/issue"]),
        issn: field(raw, &["/ISSN/0", "/primary_location/source/issn_l", "/primary_location/source/issn/0", "/journal/issn"]),
        pages: pages(raw),
        publisher: publisher(raw),
        isbn: field(raw, &["/ISBN/0", "/isbn"]),
        oa_url,
        openalex_id: if source.starts_with("OpenAlex") && !w.id.is_empty() { field(raw, &["/id"]) } else { String::new() },
    }
}

/// 合并同一 DOI 的多源补丁，保留先到字段。
pub(super) fn combine(target: &mut EnrichedMetadata, next: EnrichedMetadata) {
    if target.authors.is_empty() { target.authors = next.authors; }
    if target.year.is_none() { target.year = next.year; }
    if target.citations.is_none() && next.citations.is_some() {
        target.citations = next.citations;
        target.citation_source = next.citation_source;
    }
    if (target.abstract_text.ends_with('…') || target.abstract_text.ends_with("..."))
        && !next.abstract_text.ends_with('…') && !next.abstract_text.ends_with("...") && !next.abstract_text.is_empty() {
        target.abstract_text.clone_from(&next.abstract_text);
    }
    for (dest, value) in [(&mut target.title, next.title), (&mut target.venue, next.venue),
        (&mut target.doi, next.doi), (&mut target.abstract_text, next.abstract_text), (&mut target.url, next.url),
        (&mut target.volume, next.volume), (&mut target.issue, next.issue), (&mut target.pages, next.pages),
        (&mut target.issn, next.issn), (&mut target.publisher, next.publisher), (&mut target.isbn, next.isbn),
        (&mut target.oa_url, next.oa_url), (&mut target.openalex_id, next.openalex_id), (&mut target.source, next.source)] {
        if dest.trim().is_empty() && !value.is_empty() { *dest = value; }
    }
}
