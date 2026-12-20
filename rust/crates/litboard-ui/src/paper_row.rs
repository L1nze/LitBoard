//! 文献表行投影结构与 `UiViewState` 便捷查询辅助方法。

use crate::state::UiViewState;
use crate::state_types::{EditPaperDraft, PaperAnnotationView, PaperAttachmentView, StatusFilter};
use litboard_types::PaperId;

/// 文献表行与详情面板共用的文献投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperRowView {
    /// 文献标识。
    pub id: PaperId,
    /// 引用键。
    pub citekey: String,
    /// 标题。
    pub title: String,
    /// 作者摘要串。
    pub authors: String,
    /// 出版年份。
    pub year: Option<i64>,
    /// 期刊或会议名。
    pub venue: String,
    /// 期刊分区标签（如 `Q1` / `CCF-A`）。
    pub journal_rank: String,
    /// 阅读状态（`unread` / `reading`）。
    pub status: String,
    /// 评分（0–5）。
    pub rating: u8,
    /// DOI。
    pub doi: String,
    /// 摘要文本。
    pub abstract_text: String,
    /// 首条阅读笔记投影。
    pub notes: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 所属目录列表。
    pub folder_ids: Vec<String>,
    /// 是否有本地 PDF 附件。
    pub has_local_pdf: bool,
    /// 是否有在线原文链接。
    pub has_online_link: bool,
    /// 附件详情列表。
    pub attachments: Vec<PaperAttachmentView>,
    /// PDF/EPUB 批注列表。
    pub annotations: Vec<PaperAnnotationView>,
    /// 是否在回收站中。
    pub deleted: bool,
    /// 最近阅读时间戳。
    pub last_read_at: Option<i64>,
    /// 添加时间戳（毫秒，供扩展列显示）。
    pub added_at: i64,
    /// 修改时间戳（毫秒，供扩展列显示）。
    pub updated_at: i64,
}

impl UiViewState {
    /// 返回当前选中的文献投影。
    pub fn selected_paper(&self) -> Option<&PaperRowView> {
        self.selected_row.and_then(|idx| self.visible_papers.get(idx))
    }

    /// 返回当前是否存在任意激活的筛选条件。
    pub fn has_active_filters(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.status_filter != StatusFilter::All
            || self.selected_tag.is_some()
            || self.selected_year.is_some()
            || self.selected_folder.is_some()
            || self.fulltext_enabled
    }

    /// 将当前选中文献填入行内编辑草稿并进入编辑态。
    pub fn begin_inline_edit(&mut self) {
        if let Some(p) = self.selected_paper().cloned() {
            self.edit_draft = EditPaperDraft {
                paper_id: Some(p.id),
                title: p.title,
                authors: p.authors,
                year: p.year.map(|y| y.to_string()).unwrap_or_default(),
                venue: p.venue,
                doi: p.doi,
                tags: p.tags.join(", "),
                notes: p.notes,
            };
            self.detail_editing = true;
        }
    }
}
