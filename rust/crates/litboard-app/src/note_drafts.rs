//! 笔记草稿基线、切换保护与权威笔记保存。

use super::{AppState, DispatchEffects};
use crate::actions_library::now_millis;
use crate::projection::project_paper_notes;
use litboard_model::NoteSnapshot;
use litboard_types::PaperId;

impl AppState {
    /// 查找兼容投影对应的最早有效笔记。
    fn primary_note(&self, pid: &PaperId) -> Option<NoteSnapshot> {
        self.workspace_ref().notes.iter().filter(|n| {
            n.paper_id == pid.as_str() && n.deleted_at.is_none()
        }).min_by_key(|n| n.created_at).cloned()
    }

    /// 单独投影焦点文献的首条笔记。
    pub(crate) fn sync_focused_primary_note(&mut self) {
        let focus = self.view.focused_paper().map(|paper| &paper.id);
        let selected = self.view.selected_paper().map(|paper| &paper.id);
        self.view.focused_primary_note = focus.filter(|id| Some(*id) != selected)
            .and_then(|id| self.primary_note(id))
            .map(|note| litboard_ui::PaperNoteView {
                id: note.id.clone(), paper_id: note.paper_id.clone(), title: note.title.clone(),
                content: self.editor_text(&note), legacy_html: crate::rich_note::is_html(&note),
            });
    }

    /// 从权威笔记刷新干净编辑器，保护未提交文本。
    pub(crate) fn refresh_note_editors(&mut self) {
        self.refresh_detail_note();
        self.refresh_reader_note();
    }

    /// 读取文献库范围内的笔记编辑投影。
    pub(crate) fn editor_text(&self, note: &NoteSnapshot) -> String {
        let papers = crate::rich_note::sources(&self.workspace_ref().papers);
        crate::reader_note_export::export_note_markdown(note, &papers)
    }

    /// 写入正文并保留旧富文本来源。
    pub(crate) fn set_note_text(&self, note: &mut NoteSnapshot, text: &str) {
        let papers = crate::rich_note::sources(&self.workspace_ref().papers);
        crate::rich_note::edit(note, text, &papers);
    }

    /// 同步详情当前文献的首条笔记。
    fn refresh_detail_note(&mut self) {
        if self.detail_note_dirty() { return; }
        let pid = self.view.selected_paper().map(|p| p.id.clone());
        let note = pid.as_ref().and_then(|id| self.primary_note(id));
        let content = note.as_ref().map(|n| self.editor_text(n)).unwrap_or_default();
        let wb = &mut self.view.reader_workbench;
        wb.detail_notes_paper_id = pid;
        wb.detail_note_id = note.as_ref().map(|n| n.id.clone());
        wb.detail_notes_base = content.clone();
        wb.detail_notes_draft = content;
    }

    /// 同步本篇及主题笔记，保护未提交草稿。
    fn refresh_reader_note(&mut self) {
        let notes = self.view.reader_tabs.iter().find(|tab| Some(&tab.id) == self.view.active_tab_id.as_ref())
            .map(|tab| {
                let ws = self.workspace_ref();
                let mut notes = project_paper_notes(ws, tab.paper_id.as_str());
                notes.extend(project_paper_notes(ws, ""));
                notes
            }).unwrap_or_default();
        let dirty = self.reader_note_dirty();
        let wb = &mut self.view.reader_workbench;
        if !dirty {
            let note = notes.iter().find(|n| Some(&n.id) == wb.active_note_id.as_ref()).or_else(|| notes.first());
            wb.active_note_id = note.map(|n| n.id.clone());
            wb.note_draft_content = note.map(|n| n.content.clone()).unwrap_or_default();
            wb.note_draft_base = wb.note_draft_content.clone();
        }
        wb.reader_notes = notes;
    }

    /// 检测详情草稿是否待提交。
    fn detail_note_dirty(&self) -> bool {
        let wb = &self.view.reader_workbench;
        wb.detail_notes_paper_id.is_some() && (wb.detail_notes_failed || wb.detail_notes_draft != wb.detail_notes_base)
    }

    /// 检测阅读器草稿是否待提交。
    fn reader_note_dirty(&self) -> bool {
        let wb = &self.view.reader_workbench;
        wb.active_note_id.is_some() && (wb.note_draft_failed || wb.note_draft_content != wb.note_draft_base)
    }

    /// 检测完整表单笔记是否待提交。
    fn form_note_dirty(&self) -> bool {
        let wb = &self.view.reader_workbench;
        wb.edit_notes_failed || wb.edit_notes_base.as_ref().is_some_and(|(_, base)| self.view.edit_draft.notes != *base)
    }

    /// 为界面和退出关闭检查所有笔记草稿。
    pub(crate) fn has_note_drafts(&self) -> bool {
        self.detail_note_dirty() || self.reader_note_dirty() || self.form_note_dirty()
            || self.inline_note_dirty() || self.new_paper_note_dirty()
            || self.view.workspace_notes.values().any(litboard_ui::WorkspaceNoteView::dirty)
    }

    /// 保存行内和内嵌草稿，必要时也保存表单笔记。
    pub(crate) fn flush_note_drafts(&mut self, include_form: bool, fx: &mut DispatchEffects) -> bool {
        self.flush_existing_note_drafts(include_form, fx) && (!include_form || self.flush_new_paper_note(fx))
    }

    /// 提交已有笔记草稿，兼顾防抖与切换。
    pub(crate) fn flush_existing_note_drafts(&mut self, include_form: bool, fx: &mut DispatchEffects) -> bool {
        self.view.reader_workbench.note_input_at = None;
        let ok = (!self.detail_note_dirty() || self.flush_detail_note(fx))
            && (!self.reader_note_dirty() || self.flush_reader_note(fx))
            && self.flush_workspace_notes(fx)
            && self.flush_inline_note_edit(fx)
            && (!include_form || self.flush_paper_form(fx));
        self.refresh_note_editors();
        ok
    }

    /// 将失败的详情编辑保留在原文献，便于重试。
    pub(crate) fn restore_note_editor_after_failure(&mut self) {
        if !self.detail_note_dirty() && self.form_note_dirty()
            && self.view.focused_paper().map(|paper| &paper.id) == self.view.edit_draft.paper_id.as_ref()
        {
            self.view.detail_editing = true;
            return;
        }
        let wb = &self.view.reader_workbench;
        let pid = if self.detail_note_dirty() { wb.detail_notes_paper_id.as_ref() }
            else if self.form_note_dirty() { self.view.edit_draft.paper_id.as_ref() }
            else { None };
        if let Some(pid) = pid && let Some(row) = self.view.visible_papers.iter().position(|p| &p.id == pid) {
            self.view.selected_row = Some(row);
            self.view.detail_editing = self.form_note_dirty() && self.view.edit_draft.paper_id.as_ref() == Some(pid);
            self.sync_selected_paper_extras();
        }
    }

    /// 拒绝覆盖已经变化或消失的笔记。
    fn note_conflict(&mut self, fx: &mut DispatchEffects) {
        let message = "笔记保存冲突：原笔记已变化，草稿仍保留，请核对后重试。".to_owned();
        self.view.status_banner = Some(message.clone());
        fx.toast = Some(message);
    }

    /// 按正文基线构造最早有效笔记的变更。
    fn prepare_primary_note(&mut self, pid: &PaperId, base: Option<(Option<&str>, &str)>, content: &str,
        fx: &mut DispatchEffects) -> Result<Option<NoteSnapshot>, ()> {
        let current = self.primary_note(pid);
        let current_text = current.as_ref().map(|n| self.editor_text(n)).unwrap_or_default();
        let current_id = current.as_ref().map(|n| n.id.as_str());
        if !self.workspace_ref().papers.iter().any(|p| &p.id == pid)
            || base.is_some_and(|(id, text)| id != current_id || (text != current_text && current_text != content)) {
            self.note_conflict(fx);
            return Err(());
        }
        if current_text == content || current.as_ref().is_some_and(|n| n.content == content) { return Ok(None); }
        let mut note = current.unwrap_or_else(|| self.new_primary_note(pid));
        self.set_note_text(&mut note, content);
        note.updated_at = now_millis();
        Ok(Some(note))
    }

    /// 创建无笔记文献的独立 Markdown 笔记。
    fn new_primary_note(&mut self, pid: &PaperId) -> NoteSnapshot {
        let now = now_millis();
        NoteSnapshot {
            id: format!("note_{now}_{}_{}", std::process::id(), self.next_seq()), paper_id: pid.as_str().to_owned(),
            source_library_id: None, zotero_key: None, title: String::new(), content: String::new(),
            format: "markdown".into(), source_markdown: None, source_html: None, source_meta: None,
            assets: None, created_at: now, updated_at: now, deleted_at: None,
        }
    }

    /// 保存详情草稿并保留失败状态。
    fn flush_detail_note(&mut self, fx: &mut DispatchEffects) -> bool {
        let wb = &self.view.reader_workbench;
        let pid = wb.detail_notes_paper_id.clone().expect("dirty detail has paper");
        let (id, base, content) = (wb.detail_note_id.clone(), wb.detail_notes_base.clone(), wb.detail_notes_draft.clone());
        let label = self.workspace_ref().papers.iter().find(|paper| paper.id == pid)
            .map_or_else(|| pid.as_str().to_owned(), |paper| paper.title.clone());
        let Ok(note) = self.prepare_primary_note(&pid, Some((id.as_deref(), &base)), &content, fx) else {
            self.label_note_save_error(&label, fx);
            return false;
        };
        let saved = self.commit_note_change(note, fx);
        if !saved { self.label_note_save_error(&label, fx); }
        let id = self.primary_note(&pid).map(|n| n.id);
        let wb = &mut self.view.reader_workbench;
        wb.detail_note_id = id.clone();
        wb.detail_notes_base = content.clone();
        wb.detail_notes_failed = !saved;
        if self.view.edit_draft.paper_id.as_ref() == Some(&pid)
            && let Some((target, baseline)) = &mut wb.edit_notes_base
            && *baseline == content { *target = id; }
        saved
    }

    /// 保存活动阅读笔记草稿，检查原正文基线。
    fn flush_reader_note(&mut self, fx: &mut DispatchEffects) -> bool {
        let wb = &self.view.reader_workbench;
        let id = wb.active_note_id.clone().expect("dirty reader has note");
        let (base, content) = (wb.note_draft_base.clone(), wb.note_draft_content.clone());
        let Some(mut note) = self.workspace_ref().notes.iter().find(|n| n.deleted_at.is_none() && n.id == id).cloned() else {
            self.note_conflict(fx);
            self.label_note_save_error(&id, fx);
            return false;
        };
        let label = if note.title.trim().is_empty() { id } else { note.title.clone() };
        let current = self.editor_text(&note);
        if current != base && current != content {
            self.note_conflict(fx);
            self.label_note_save_error(&label, fx);
            return false;
        }
        let change = (current != content).then(|| {
            self.set_note_text(&mut note, &content);
            note.updated_at = now_millis();
            note
        });
        let saved = self.commit_note_change(change, fx);
        if !saved { self.label_note_save_error(&label, fx); }
        let wb = &mut self.view.reader_workbench;
        wb.note_draft_base = content;
        wb.note_draft_failed = !saved;
        saved
    }

    /// 标明保存失败的笔记或所属文献。
    pub(crate) fn label_note_save_error(&self, label: &str, fx: &mut DispatchEffects) {
        let reason = fx.toast.take().unwrap_or_default();
        fx.toast = Some(self.workspace_message(
            &format!("「{label}」的笔记保存失败。{reason}"),
            &format!("Could not save the note for “{label}”. {reason}"),
        ));
    }

    /// 完整编辑仅在用户修改笔记时构造变更。
    pub(crate) fn prepare_form_note(&mut self, pid: &PaperId, content: &str, fx: &mut DispatchEffects)
        -> Result<Option<NoteSnapshot>, ()> {
        let base = (self.view.edit_draft.paper_id.as_ref() == Some(pid))
            .then(|| self.view.reader_workbench.edit_notes_base.clone()).flatten();
        if base.as_ref().is_some_and(|(_, text)| text == content) { return Ok(None); }
        self.prepare_primary_note(pid, base.as_ref().map(|(id, text)| (id.as_deref(), text.as_str())), content, fx)
    }

    /// 从已提交的首条笔记更新表单基线。
    pub(crate) fn rebase_form_note(&mut self, pid: &PaperId) {
        let note = self.primary_note(pid);
        let content = note.as_ref().map(|note| self.editor_text(note)).unwrap_or_default();
        self.view.edit_draft.notes.clone_from(&content);
        self.view.reader_workbench.edit_notes_base = Some((note.map(|note| note.id), content));
        self.view.reader_workbench.edit_notes_failed = false;
    }

    /// 提交笔记变更，重试时避免重复历史记录。
    fn commit_note_change(&mut self, note: Option<NoteSnapshot>, fx: &mut DispatchEffects) -> bool {
        if let Some(note) = note { self.persist_reader_note(note, fx) } else { self.persist_action(fx) }
    }

    /// 仅修改标签，避免旧表单覆盖其他字段。
    pub(crate) fn handle_set_paper_tags(&mut self, pid: &PaperId, tags: Vec<String>, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        paper.tags = tags;
        paper.updated_at = now_millis();
        if self.persist_paper_action(paper, fx) { fx.toast = Some("标签已保存".into()); }
    }

    /// 切换至指定阅读笔记，草稿已由分发器保存。
    pub(crate) fn select_workbench_note(&mut self, id: String) {
        self.refresh_reader_note();
        let wb = &mut self.view.reader_workbench;
        if let Some(note) = wb.reader_notes.iter().find(|n| n.id == id) {
            wb.active_note_id = Some(id);
            wb.note_draft_base = note.content.clone();
            wb.note_draft_content = note.content.clone();
        }
    }
}
