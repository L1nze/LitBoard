//! 新增文献草稿中的完整题录一次写入。
use litboard_model::PaperSnapshot;
use litboard_ui::AddPaperDraft;

/// 填入用户确认的新建题录字段。
pub(super) fn fill_add_metadata(p: &mut PaperSnapshot, draft: &AddPaperDraft, abstract_text: &str) {
    for (dest, value) in [(&mut p.volume, &draft.volume), (&mut p.issue, &draft.issue),
        (&mut p.pages, &draft.pages), (&mut p.issn, &draft.issn), (&mut p.isbn, &draft.isbn),
        (&mut p.publisher, &draft.publisher), (&mut p.url, &draft.url), (&mut p.oa_url, &draft.oa_url),
        (&mut p.openalex_id, &draft.openalex_id)] {
        *dest = value.trim().to_owned();
    }
    p.abstract_text = abstract_text.trim().to_owned();
    p.citations = draft.citations.trim().parse::<i64>().ok().filter(|n| *n >= 0);
    if p.citations.is_some() { p.citation_source = draft.citation_source.clone(); }
}
