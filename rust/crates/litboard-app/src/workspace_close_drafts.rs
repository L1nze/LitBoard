//! 关闭前统一保存有效草稿，并保留需要手工处理的编辑。

use crate::state::{AppState, DispatchEffects};
use litboard_ui::{ReaderTabView, WorkspaceTab};

impl AppState {
    /// 先提交完整文献表单，再保存笔记草稿。
    pub(crate) fn flush_close_drafts(&mut self, fx: &mut DispatchEffects) -> bool {
        if !self.flush_paper_form(fx) { return false; }
        if self.view.detail_editing && self.view.edit_draft.paper_id.is_none() {
            fx.toast = Some(self.workspace_message(
                "文献表单缺少原文献。请先退出该表单，再重试。",
                "The details form has no source paper. Leave the form and try again.",
            ));
            return false;
        }
        let saved = self.flush_note_drafts(false, fx) && self.flush_new_paper_note(fx);
        if !saved { self.restore_note_editor_after_failure(); }
        saved
    }

    /// 返回当前窗口内需手工完成的阅读草稿。
    pub(crate) fn window_reader_draft_notice(&self) -> Option<String> {
        self.view.workspace.all_tabs().into_iter().find_map(|tab| match tab {
            WorkspaceTab::Reader(id) => self.reader_draft_notice(&id),
            _ => None,
        })
    }

    /// 告知用户是哪一个阅读标签还有批注草稿。
    pub(super) fn reader_draft_notice(&self, id: &str) -> Option<String> {
        let tab = self.view.reader_tabs.iter().find(|tab| tab.id == id)?;
        let wb = &self.view.reader_workbench;
        let manual = self.view.active_tab_id.as_deref() == Some(id)
            && (self.reader_comment_changed(tab)
                || (wb.note_new_open && !wb.note_new_title.trim().is_empty()));
        let epub = wb.epub_views.get(id).is_some_and(|view| view.popover_open && !view.popover_comment.trim().is_empty());
        if !manual && !epub && tab.excerpt_comment.trim().is_empty() { return None; }
        let title = &tab.title;
        Some(self.workspace_message(
            &format!("「{title}」有未完成的批注或新笔记。请先保存或取消该草稿。"),
            &format!("“{title}” has an unfinished annotation or new note. Save or cancel the draft first."),
        ))
    }

    /// 只拦截确实改动的批注评论。
    fn reader_comment_changed(&self, tab: &ReaderTabView) -> bool {
        let wb = &self.view.reader_workbench;
        let Some(id) = wb.editing_comment_id.as_deref() else { return false; };
        let original = self.workspace_ref().papers.iter().find(|paper| paper.id == tab.paper_id)
            .and_then(|paper| crate::reader_services::resolved_annotations(paper).find(|item| item.id == id));
        original.map_or_else(
            || !wb.editing_comment_draft.trim().is_empty(),
            |annotation| annotation.comment != wb.editing_comment_draft,
        )
    }
}
