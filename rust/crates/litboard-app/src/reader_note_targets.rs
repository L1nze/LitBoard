//! 阅读器笔记目标与附件范围校验。

use super::{AppState, DispatchEffects, NoteSnapshot, PaperId};
use crate::actions_library::now_millis;
use crate::reader_services::attachment_annotations;
use litboard_model::{AnnotationSnapshot, PaperSnapshot};
use litboard_ui::ReaderTabView;

/// 仅允许当前文献和未删除的主题笔记。
pub(crate) fn belongs_to_reader(note: &NoteSnapshot, pid: &PaperId) -> bool {
    note.deleted_at.is_none() && (note.paper_id.is_empty() || note.paper_id == pid.as_str())
}

impl AppState {
    /// 读取活动阅读标签，避免误用库内选区。
    pub(crate) fn workbench_tab(&self, pid: &PaperId) -> Option<&ReaderTabView> {
        self.view.reader_tabs.iter().find(|tab| &tab.paper_id == pid && Some(&tab.id) == self.view.active_tab_id.as_ref())
    }

    /// 校验显式或当前目标，失效时终止写入。
    pub(crate) fn reader_note_target(&self, pid: &PaperId, target: Option<&str>) -> Result<Option<NoteSnapshot>, String> {
        let ws = self.workspace_ref();
        let selected = self.workbench_tab(pid).and(self.view.reader_workbench.active_note_id.as_deref());
        if let Some(id) = target.or(selected) {
            return ws.notes.iter().find(|n| n.id == id && belongs_to_reader(n, pid)).cloned().map(Some)
                .ok_or_else(|| "所选笔记已删除或不属于当前文献，请重新选择".into());
        }
        Ok(ws.notes.iter().find(|n| n.deleted_at.is_none() && n.paper_id == pid.as_str()).cloned())
    }

    /// 只接收当前附件内的批注。
    pub(super) fn selected_marks<'a>(&'a self, paper: &'a PaperSnapshot, ids: &[String]) -> Vec<&'a AnnotationSnapshot> {
        let att = self.workbench_tab(&paper.id).map_or_else(|| super::primary_attachment(paper), |tab| tab.attachment_id.as_str());
        attachment_annotations(paper, att).filter(|a| ids.contains(&a.id)).collect()
    }

    /// 按原文追加，保存成功后切换编辑器。
    pub(crate) fn append_reader_block(&mut self, pid: &PaperId, target: Option<&str>, block: String,
        title: String, new: bool, fx: &mut DispatchEffects) -> bool {
        let existing = if new { None } else {
            match self.reader_note_target(pid, target) {
                Ok(note) => note,
                Err(error) => { fx.toast = Some(error); return false; }
            }
        };
        let now = now_millis();
        let mut note = existing.unwrap_or_else(|| NoteSnapshot {
            id: format!("note_reader_{now}_{}_{}", std::process::id(), self.next_seq()),
            paper_id: pid.as_str().to_owned(), source_library_id: None, zotero_key: None, title,
            content: String::new(), format: "markdown".into(), source_markdown: None, source_html: None,
            source_meta: None, assets: None, created_at: now, updated_at: now, deleted_at: None,
        });
        let mut content = self.editor_text(&note);
        if !content.is_empty() && !content.ends_with("\n\n") {
            if !content.ends_with('\n') { content.push('\n'); }
            content.push('\n');
        }
        content.push_str(&block);
        self.set_note_text(&mut note, &content);
        note.updated_at = now;
        let id = note.id.clone();
        if !self.persist_reader_note(note, fx) { return false; }
        if self.workbench_tab(pid).is_some() { self.select_workbench_note(id); }
        true
    }
}
