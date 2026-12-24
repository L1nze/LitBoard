//! 合并明确修改的题录字段并检测过期输入。

use litboard_ui::EditPaperDraft;

/// 枚举可编辑的题录字段，笔记单独核对。
macro_rules! metadata_fields {
    ($field:ident) => {
        $field!(title, "标题"); $field!(authors, "作者"); $field!(year, "年份");
        $field!(entry_type, "条目类型"); $field!(venue, "期刊或会议"); $field!(volume, "卷号");
        $field!(issue, "期号"); $field!(pages, "页码"); $field!(language, "语种");
        $field!(publisher, "出版商"); $field!(issn, "ISSN"); $field!(isbn, "ISBN");
        $field!(doi, "DOI"); $field!(url, "原文链接"); $field!(citekey, "引用键");
        $field!(abstract_text, "摘要"); $field!(tags, "标签");
    };
}

/// 折叠状态变化不会使表单待保存。
pub(super) fn input_changed(draft: &EditPaperDraft, base: &EditPaperDraft) -> bool {
    macro_rules! compare_field {
        ($field:ident, $label:literal) => {
            if draft.$field != base.$field { return true; }
        };
    }
    metadata_fields!(compare_field);
    draft.notes != base.notes
}

/// 只合并用户修改且未被其他位置改写的字段。
pub(super) fn merge_fields(
    draft: &EditPaperDraft, actual: &EditPaperDraft, bases: Option<(&EditPaperDraft, &EditPaperDraft)>,
) -> Result<EditPaperDraft, &'static str> {
    let (input, source) = bases.filter(|(input, source)| input.paper_id == draft.paper_id
        && source.paper_id == draft.paper_id).unwrap_or((actual, actual));
    let mut merged = actual.clone();
    macro_rules! merge_field {
        ($field:ident, $label:literal) => {
            if draft.$field != input.$field {
                if actual.$field != source.$field && actual.$field != draft.$field {
                    return Err($label);
                }
                merged.$field.clone_from(&draft.$field);
            }
        };
    }
    metadata_fields!(merge_field);
    Ok(merged)
}

/// 刷新未触碰的字段，保留已有输入和光标。
pub(super) fn refresh_untouched_fields(draft: &mut EditPaperDraft, base: &EditPaperDraft, saved: &EditPaperDraft) {
    macro_rules! refresh_field {
        ($field:ident, $label:literal) => {
            if draft.$field == base.$field { draft.$field.clone_from(&saved.$field); }
        };
    }
    metadata_fields!(refresh_field);
}
