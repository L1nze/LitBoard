//! 文献元数据检索与相关性排序（覆盖标题、作者、期刊、DOI、标签与摘要）。

use crate::matcher::fold_text;
use serde::{Deserialize, Serialize};

/// 参与元数据检索的文献投影记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataCandidate {
    /// 文献 ID。
    pub paper_id: String,
    /// 标题。
    pub title: String,
    /// 作者列表。
    pub authors: Vec<String>,
    /// 期刊或会议名。
    pub venue: String,
    /// DOI 标识。
    pub doi: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 摘要文本。
    pub abstract_text: String,
}

/// 元数据检索命中与相关性得分。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSearchHit {
    /// 文献 ID。
    pub paper_id: String,
    /// 综合相关性得分（越高越靠前）。
    pub score: u32,
    /// 命中的字段名列表。
    pub matched_fields: Vec<String>,
}

/// 在文献元数据集合上执行多词相关性检索并按得分降序返回。
pub fn search_metadata(
    candidates: &[MetadataCandidate],
    query: &str,
    limit: usize,
) -> Vec<MetadataSearchHit> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| fold_text(t).trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if terms.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut hits: Vec<MetadataSearchHit> = candidates
        .iter()
        .filter_map(|c| score_candidate(c, &terms))
        .collect();
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.paper_id.cmp(&b.paper_id)));
    hits.truncate(limit);
    hits
}

/// 计算单条文献元数据对所有查询词的加权匹配分。
fn score_candidate(c: &MetadataCandidate, terms: &[String]) -> Option<MetadataSearchHit> {
    let title = fold_text(&c.title).to_lowercase();
    let authors = fold_text(&c.authors.join(" ")).to_lowercase();
    let venue = fold_text(&c.venue).to_lowercase();
    let doi = c.doi.to_lowercase();
    let tags = fold_text(&c.tags.join(" ")).to_lowercase();
    let abs = fold_text(&c.abstract_text).to_lowercase();

    let mut score = 0u32;
    let mut fields = Vec::new();
    for term in terms {
        let mut term_hit = false;
        score += match_field(&title, term, 50, "title", &mut fields, &mut term_hit);
        score += match_field(&doi, term, 45, "doi", &mut fields, &mut term_hit);
        score += match_field(&authors, term, 30, "authors", &mut fields, &mut term_hit);
        score += match_field(&tags, term, 25, "tags", &mut fields, &mut term_hit);
        score += match_field(&venue, term, 20, "venue", &mut fields, &mut term_hit);
        score += match_field(&abs, term, 10, "abstract", &mut fields, &mut term_hit);
        if !term_hit {
            return None;
        }
    }
    Some(MetadataSearchHit {
        paper_id: c.paper_id.clone(),
        score,
        matched_fields: fields,
    })
}

/// 检查单个字段是否命中当前查询词并累计字段分。
fn match_field(
    hay: &str,
    term: &str,
    weight: u32,
    field: &str,
    matched: &mut Vec<String>,
    term_hit: &mut bool,
) -> u32 {
    if hay.contains(term) {
        *term_hit = true;
        if !matched.iter().any(|f| f == field) {
            matched.push(field.to_owned());
        }
        weight
    } else {
        0
    }
}
