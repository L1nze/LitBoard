//! 普通关键词相关度（与旧版字段权重一致）。

use crate::matcher::{QueryContext, note_text};
use crate::text::normalize;
use litboard_model::PaperSnapshot;
use std::collections::HashSet;

/// 判断普通关键词并预先规范化查询词。
pub fn plain_terms(query: &str) -> Option<Vec<String>> {
    if query.contains(['(', ')', '"', '/', '!', ':', '=', '<', '>'])
        || query
            .split_whitespace()
            .any(|w| matches!(w, "AND" | "OR" | "NOT") || (w.starts_with('-') && w.len() > 1))
    {
        return None;
    }
    let mut seen = HashSet::new();
    Some(
        normalize(query)
            .split_whitespace()
            .filter(|w| seen.insert((*w).to_owned()))
            .map(str::to_owned)
            .collect(),
    )
}

/// 所有词均须命中，标题、标签、引用键及完整短语优先。
pub fn plain_score(
    paper: &PaperSnapshot,
    ctx: &QueryContext<'_>,
    terms: &[String],
) -> Option<usize> {
    let fields = normalized_fields(paper, ctx);
    if !terms
        .iter()
        .all(|t| fields.iter().any(|(value, _)| value.contains(t)))
    {
        return None;
    }
    let phrase = terms.join(" ");
    Some(
        fields
            .iter()
            .map(|(value, weight)| {
                let count = terms.iter().filter(|t| value.contains(t.as_str())).count();
                (count
                    + if terms.len() > 1 && value.contains(&phrase) {
                        2
                    } else {
                        0
                    })
                    * weight
            })
            .sum(),
    )
}

/// 生成文献检索字段的规范化文本及相关度权重。
fn normalized_fields(paper: &PaperSnapshot, ctx: &QueryContext<'_>) -> [(String, usize); 7] {
    [
        (normalize(&paper.title), 50),
        (normalize(&paper.tags.join(" ")), 30),
        (normalize(&paper.key), 24),
        (normalize(&paper.authors.join(" ")), 20),
        (normalize(&paper.venue), 18),
        (normalize(&paper.abstract_text), 8),
        (normalize(&note_text(paper, ctx)), 6),
    ]
}
