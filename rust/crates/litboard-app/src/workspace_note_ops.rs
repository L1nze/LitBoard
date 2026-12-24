//! 独立笔记标签的身份校验、草稿保存、刷新与拖入引文。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::NoteSnapshot;
use litboard_types::PaperId;
use litboard_ui::{UiLanguage, WorkspaceNoteVersion, WorkspaceNoteView, WorkspaceTab};
use std::collections::HashSet;

#[cfg(test)]
#[path = "workspace_note_tests.rs"]
mod tests;

impl AppState {
    /// 打开经过归属核对的笔记标签。
    pub(crate) fn open_workspace_note(&mut self, paper_id: Option<&PaperId>, note_id: &str, fx: &mut DispatchEffects) {
        if !self.restore_workspace_note(paper_id, note_id) {
            fx.toast = Some(self.workspace_note_missing());
            return;
        }
        let tab = WorkspaceTab::Note { paper_id: paper_id.cloned(), note_id: note_id.into() };
        if self.view.workspace.contains(&tab) {
            self.focus_workspace_tab(&tab);
            return;
        }
        self.view.workspace.open(tab);
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
    }

    /// 恢复有效笔记投影而不改变当前窗格。
    pub(crate) fn restore_workspace_note(&mut self, paper_id: Option<&PaperId>, note_id: &str) -> bool {
        let Some(note) = self.workspace_note(paper_id, note_id) else { return false };
        if !self.view.workspace_notes.contains_key(note_id) {
            let view = self.project_workspace_note(note, paper_id.cloned());
            self.view.workspace_notes.insert(note_id.into(), view);
        }
        true
    }

    /// 检查笔记仍属于同一个有效文献。
    fn workspace_note(&self, paper_id: Option<&PaperId>, note_id: &str) -> Option<&NoteSnapshot> {
        let ws = self.workspace_ref();
        if let Some(id) = paper_id && !ws.papers.iter().any(|paper| &paper.id == id && paper.deleted_at.is_none()) {
            return None;
        }
        let owner = paper_id.map(PaperId::as_str).unwrap_or_default();
        ws.notes.iter().find(|note| note.id == note_id && note.paper_id == owner && note.deleted_at.is_none())
    }

    /// 保留原文投影与最后保存的版本。
    fn project_workspace_note(&self, note: &NoteSnapshot, paper_id: Option<PaperId>) -> WorkspaceNoteView {
        let content = self.editor_text(note);
        WorkspaceNoteView {
            paper_id, title: note.title.clone(), content: content.clone(), preview: false,
            legacy_html: crate::rich_note::is_html(note), problem: None,
            base: WorkspaceNoteVersion { title: note.title.clone(), content, created_at: note.created_at, updated_at: note.updated_at },
        }
    }

    /// 保存单条笔记并拒绝写入过期草稿。
    pub(crate) fn save_workspace_note(&mut self, paper_id: Option<&PaperId>, note_id: &str, fx: &mut DispatchEffects) -> bool {
        let Some(view) = self.view.workspace_notes.get(note_id).filter(|view| view.paper_id.as_ref() == paper_id) else { return false };
        if !view.dirty() { return true; }
        let Some(current) = self.workspace_note(paper_id, note_id) else {
            return self.note_tab_problem(note_id, self.workspace_note_missing(), fx);
        };
        let latest = self.project_workspace_note(current, paper_id.cloned());
        let same_draft = latest.title == view.title && latest.content == view.content;
        if latest.base.created_at != view.base.created_at || !same_draft && latest.base != view.base {
            return self.note_tab_problem(note_id, self.workspace_note_conflict(), fx);
        }
        if !same_draft {
            let mut note = current.clone();
            note.title = view.title.trim().to_owned();
            if latest.content != view.content { self.set_note_text(&mut note, &view.content); }
            note.updated_at = now_millis().max(note.updated_at.saturating_add(1));
            if !self.persist_reader_note(note, fx) {
                self.label_workspace_note_error(note_id, fx);
                return false;
            }
        }
        self.discard_workspace_note_draft(paper_id, note_id);
        true
    }

    /// 放弃草稿并从原笔记读取最新版本。
    pub(crate) fn discard_workspace_note_draft(&mut self, paper_id: Option<&PaperId>, note_id: &str) {
        let Some(old) = self.view.workspace_notes.get(note_id).filter(|note| note.paper_id.as_ref() == paper_id) else { return };
        let preview = old.preview;
        if let Some(current) = self.workspace_note(paper_id, note_id) {
            let mut updated = self.project_workspace_note(current, paper_id.cloned());
            updated.preview = preview;
            self.view.workspace_notes.insert(note_id.to_owned(), updated);
        } else {
            let problem = self.workspace_note_missing();
            if let Some(note) = self.view.workspace_notes.get_mut(note_id) {
                note.problem = Some(problem);
                note.title.clone_from(&note.base.title);
                note.content.clone_from(&note.base.content);
            }
        }
    }

    /// 刷新无草稿笔记，保护有修改的版本。
    pub(crate) fn refresh_workspace_notes(&mut self) {
        let outdated: Vec<_> = self.view.workspace_notes.iter().filter(|(id, view)| {
            !view.dirty() && self.workspace_note(view.paper_id.as_ref(), id).is_none_or(|note| {
                view.problem.is_some() || note.updated_at != view.base.updated_at || note.created_at != view.base.created_at
                    || note.title != view.base.title
            })
        }).map(|(id, note)| (id.clone(), note.paper_id.clone())).collect();
        for (id, paper) in outdated { self.discard_workspace_note_draft(paper.as_ref(), &id); }
    }

    /// 提交本窗有修改的独立笔记。
    pub(crate) fn flush_workspace_notes(&mut self, fx: &mut DispatchEffects) -> bool {
        let dirty: Vec<_> = self.view.workspace_notes.iter().filter(|(_, view)| view.dirty())
            .map(|(id, note)| (id.clone(), note.paper_id.clone())).collect();
        dirty.into_iter().all(|(note, paper)| self.save_workspace_note(paper.as_ref(), &note, fx))
    }

    /// 记录明确拖入的文献为可定位引文。
    pub(crate) fn drop_papers_into_note(
        &mut self, paper_id: Option<&PaperId>, note_id: &str, papers: &[PaperId], fx: &mut DispatchEffects,
    ) {
        if self.workspace_note(paper_id, note_id).is_none() {
            self.note_tab_problem(note_id, self.workspace_note_missing(), fx);
            return;
        }
        let mut seen = HashSet::new();
        let links: Vec<_> = papers.iter().filter(|id| seen.insert(*id)).filter_map(|id| self.workspace_note_link(id)).collect();
        let Some(note) = self.view.workspace_notes.get_mut(note_id).filter(|note| note.paper_id.as_ref() == paper_id) else { return };
        if links.is_empty() { return; }
        if !note.content.is_empty() && !note.content.ends_with("\n\n") {
            if !note.content.ends_with('\n') { note.content.push('\n'); }
            note.content.push('\n');
        }
        note.content.push_str(&links.join("\n"));
        note.content.push('\n');
        self.save_workspace_note(paper_id, note_id, fx);
    }

    /// 生成 Word 与 Markdown 共用的文献链接。
    fn workspace_note_link(&self, id: &PaperId) -> Option<String> {
        let paper = self.workspace_ref().papers.iter().find(|paper| &paper.id == id && paper.deleted_at.is_none())?;
        let label = paper.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = if label.is_empty() { id.as_str().into() } else { label };
        let label = label.replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
        let id = litboard_platform::deep_link::encode_litboard_component(id.as_str());
        Some(format!("- [{label}](litboard://paper/{id})"))
    }

    /// 显示拒绝保存的原因并保留草稿。
    fn note_tab_problem(&mut self, id: &str, message: String, fx: &mut DispatchEffects) -> bool {
        if let Some(view) = self.view.workspace_notes.get_mut(id) { view.problem = Some(message.clone()); }
        fx.toast = Some(message);
        self.label_workspace_note_error(id, fx);
        false
    }

    /// 在保存错误中指明独立笔记。
    fn label_workspace_note_error(&self, id: &str, fx: &mut DispatchEffects) {
        let name = self.view.workspace_notes.get(id).map(|note| note.base.title.as_str())
            .filter(|title| !title.trim().is_empty()).unwrap_or(id);
        self.label_note_save_error(name, fx);
    }

    /// 提示不是当前有效笔记。
    fn workspace_note_missing(&self) -> String {
        if self.view.language == UiLanguage::EnUs { "This note has been deleted or moved.".into() }
        else { "该笔记已删除或迁移。".into() }
    }

    /// 提示其他入口已经修改笔记。
    fn workspace_note_conflict(&self) -> String {
        if self.view.language == UiLanguage::EnUs { "The saved note changed. Copy your draft before discarding it.".into() }
        else { "笔记已在其他位置更新。放弃前可复制现有草稿。".into() }
    }
}
