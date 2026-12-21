//! 规范化文献编辑表单。

use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_ui::EditPaperDraft;

/// 将编辑字段写入文献并执行规范化。
pub(super) fn apply_edit_draft_fields(paper: &mut PaperSnapshot, draft: &EditPaperDraft, new_key: &str, now: i64) {
    paper.title = draft.title.trim().to_owned();
    paper.authors = split_list(&draft.authors);
    paper.creators.clear();
    let next_year = draft.year.trim().parse::<i64>().ok();
    if next_year != paper.year {
        paper.year = next_year;
        paper.date = next_year.map(|y| y.to_string()).unwrap_or_default();
    }
    let et = draft.entry_type.trim();
    paper.entry_type = if et.is_empty() { "article".into() } else { et.to_owned() };
    paper.venue = draft.venue.trim().to_owned();
    paper.volume = draft.volume.trim().to_owned(); paper.issue = draft.issue.trim().to_owned();
    paper.pages = draft.pages.trim().to_owned(); paper.language = draft.language.trim().to_owned();
    paper.publisher = draft.publisher.trim().to_owned(); paper.issn = draft.issn.trim().to_owned();
    paper.isbn = draft.isbn.trim().to_owned(); paper.doi = draft.doi.trim().to_owned();
    paper.url = draft.url.trim().to_owned(); paper.abstract_text = draft.abstract_text.trim().to_owned();
    paper.tags = split_list(&draft.tags); paper.notes = draft.notes.clone();
    if !new_key.is_empty() && new_key != paper.key {
        paper.key = new_key.to_owned(); paper.key_pinned = true;
    } else if new_key.is_empty() {
        paper.key.clear(); paper.key_pinned = false;
    }
    paper.updated_at = now;
    normalize_paper(paper);
}

/// 按逗号或分号拆分作者或标签。
pub(super) fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}
