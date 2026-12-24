//! Scopus Search API 的标准题录、稳定身份与真实摘要规范化。

use crate::{
    AuthorEntry, EvidenceProviders, ExtId, ResearchWork,
    discovery_cn::{source_date, source_doi, source_issns, source_url, source_values},
    normalize::{generate_local_id, strip_jats_html},
};
use serde_json::Value;

/// 规范 Scopus 记录的题名、身份与元数据。
pub(super) fn normalize(row: &Value) -> Option<ResearchWork> {
    let title = text(row, "dc:title");
    if title.is_empty() {
        return None;
    }
    let (id, extra_ids) = identity(row);
    let mut work = ResearchWork {
        id,
        extra_ids,
        title: title.into(),
        doi: source_doi(text(row, "prism:doi")),
        ..ResearchWork::default()
    };
    fill_metadata(&mut work, row);
    Some(work)
}

/// 填充 Scopus 题录日期、摘要、作者等书目字段。
fn fill_metadata(work: &mut ResearchWork, row: &Value) {
    (work.pubdate, work.year) = source_date(text(row, "prism:coverDate"));
    work.abstract_text = strip_jats_html(text(row, "dc:description"));
    work.evidence_providers = EvidenceProviders {
        abstract_provider: (!work.abstract_text.is_empty()).then(|| "scopus".into()),
        snippet_provider: None,
    };
    work.issns = source_issns(
        ["prism:issn", "prism:eIssn", "prism:issn-l"]
            .iter()
            .flat_map(|key| source_values(&row[*key])),
    );
    work.authors = authors(row);
    work.work_type = work_type(row).into();
    work.source_name = text(row, "prism:publicationName").into();
    work.cited_by = row["citedby-count"]
        .as_i64()
        .or_else(|| text(row, "citedby-count").parse().ok())
        .unwrap_or_default();
    work.page_url = source_url(text(row, "prism:url")).unwrap_or_default();
}

/// EID 与 dc:identifier 使用同一稳定代理键，无原生编号时生成合法本地 ID。
fn identity(row: &Value) -> (String, Vec<ExtId>) {
    let eid = text(row, "eid");
    let native = eid
        .strip_prefix("2-s2.0-")
        .filter(|s| digits(s))
        .or_else(|| {
            text(row, "dc:identifier")
                .strip_prefix("SCOPUS_ID:")
                .filter(|s| digits(s))
        });
    if let Some(native) = native {
        let eid = format!("2-s2.0-{native}");
        (
            format!("scopus:{eid}"),
            vec![ExtId {
                kind: "scopus".into(),
                value: eid,
            }],
        )
    } else {
        (generate_local_id(), Vec::new())
    }
}

/// 判断编号是否由非空纯数字组成。
fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// 提取 Scopus 作者列表或回退创建者字段。
fn authors(row: &Value) -> Vec<AuthorEntry> {
    let mut authors: Vec<_> = row["author"]
        .as_array()
        .into_iter()
        .flatten()
        .take(50)
        .map(|entry| text(entry, "authname"))
        .filter(|name| !name.is_empty())
        .map(|name| AuthorEntry {
            name: name.into(),
            orcid: None,
        })
        .collect();
    let creator = text(row, "dc:creator");
    if authors.is_empty() && !creator.is_empty() {
        authors.push(AuthorEntry {
            name: creator.into(),
            orcid: None,
        });
    }
    authors
}

/// 按 Scopus 子类型确定标准文献类别。
fn work_type(row: &Value) -> &'static str {
    match text(row, "subtype") {
        "cp" => "proceedings-article",
        "bk" => "book",
        "ch" => "book-chapter",
        _ => "article",
    }
}

/// 读取 Scopus 字符串字段并去除首尾空白。
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}
