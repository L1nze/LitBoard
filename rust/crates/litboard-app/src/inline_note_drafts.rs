//! 自动保存侧栏行内笔记与关联笔记草稿。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::NoteSnapshot;
use litboard_types::PaperId;
use litboard_ui::{SelectionAction, UiAction, WorkspaceNoteVersion, research_view::t};
#[cfg(test)]
#[path = "inline_note_draft_tests.rs"]
mod tests;

impl AppState {
    /// 打开行内编辑并绑定原笔记版本。
    pub(crate) fn begin_inline_note_edit(&mut self, paper: Option<&PaperId>, id: &str, fx: &mut DispatchEffects) -> bool {
        if !self.flush_inline_note_edit(fx) { return false; }
        let Some(note) = self.inline_note(paper, id).cloned() else {
            let message = t(self.view.language, "原笔记已不存在或归属已改变。", "The original note is missing or belongs to another paper.");
            fx.toast = Some(message.into());
            return false;
        };
        self.set_inline_note_base(paper.cloned(), &note);
        true
    }

    /// 以存储投影初始化标题和正文草稿。
    fn set_inline_note_base(&mut self, paper: Option<PaperId>, note: &NoteSnapshot) {
        let version = self.inline_note_version(note);
        let panel = &mut self.view.agent.notes_extra;
        panel.editing_note_id = Some(note.id.clone());
        panel.editing_title.clone_from(&version.title);
        panel.editing_content.clone_from(&version.content);
        panel.editing_base = Some((paper, version));
        panel.editing_attempted = None;
        panel.editing_problem = None;
    }

    /// 保存成功后退出行内编辑。
    pub(crate) fn finish_inline_note_edit(&mut self, fx: &mut DispatchEffects) {
        if self.flush_inline_note_edit(fx) { self.clear_inline_note_edit(); }
    }

    /// 清理已结束编辑的临时状态。
    pub(crate) fn clear_inline_note_edit(&mut self) {
        let panel = &mut self.view.agent.notes_extra;
        panel.editing_note_id = None;
        panel.editing_base = None;
        panel.editing_attempted = None;
        panel.editing_problem = None;
    }

    /// 只在标题或正文变动时提交行内草稿。
    pub(crate) fn inline_note_dirty(&self) -> bool {
        let panel = &self.view.agent.notes_extra;
        panel.editing_note_id.is_some() && panel.editing_base.as_ref().is_some_and(|(_, base)| {
            panel.editing_attempted.is_some() || base.title != panel.editing_title || base.content != panel.editing_content
        })
    }

    /// 检查基线后提交当前侧栏编辑。
    pub(crate) fn flush_inline_note_edit(&mut self, fx: &mut DispatchEffects) -> bool {
        if !self.inline_note_dirty() { return true; }
        let panel = &self.view.agent.notes_extra;
        let id = panel.editing_note_id.clone().expect("draft has an ID");
        let (paper, base) = panel.editing_base.clone().expect("draft has a version");
        let title = if panel.editing_title.trim().is_empty() { base.title.clone() } else { panel.editing_title.trim().to_owned() };
        let content = panel.editing_content.clone();
        let Some(current) = self.inline_note(paper.as_ref(), &id).cloned() else {
            return self.inline_note_problem(&title, self.inline_conflict(), fx);
        };
        let latest = self.inline_note_version(&current);
        let same = latest.title == title && latest.content == content;
        let retry = panel.editing_attempted.as_ref() == Some(&latest);
        if latest.created_at != base.created_at || (!same && !retry && latest != base) {
            return self.inline_note_problem(&title, self.inline_conflict(), fx);
        }
        if !self.commit_inline_note(current, title, content, same, retry, fx) { return false; }
        if let Some(note) = self.inline_note(paper.as_ref(), &id).cloned() {
            self.set_inline_note_base(paper, &note);
            self.sync_advanced_notes();
        }
        true
    }

    /// 失败时保留本次提交版本，供原草稿重试。
    fn commit_inline_note(&mut self, mut note: NoteSnapshot, title: String, content: String,
        same: bool, retry: bool, fx: &mut DispatchEffects) -> bool {
        let saved = if same {
            !retry || self.persist_action(fx)
        } else {
            note.title.clone_from(&title);
            if self.editor_text(&note) != content { self.set_note_text(&mut note, &content); }
            note.updated_at = now_millis().max(note.updated_at.saturating_add(1));
            self.view.agent.notes_extra.editing_attempted = Some(self.inline_note_version(&note));
            self.persist_reader_note(note, fx)
        };
        if saved { return true; }
        let reason = fx.toast.take().unwrap_or_else(|| self.inline_conflict().into());
        self.inline_note_problem(&title, &reason, fx)
    }

    /// 保留笔记名称和保存失败的具体原因。
    fn inline_note_problem(&mut self, title: &str, reason: &str, fx: &mut DispatchEffects) -> bool {
        let message = note_problem(self, title, reason);
        self.view.agent.notes_extra.editing_problem = Some(message.clone());
        fx.toast = Some(message);
        false
    }

    /// 返回原笔记版本冲突提示。
    fn inline_conflict(&self) -> &'static str {
        t(self.view.language, "原笔记已修改、删除或移至其他文献。", "The original note changed, was deleted, or moved to another paper.")
    }

    /// 读取仍属于原文献的活跃笔记。
    fn inline_note(&self, paper: Option<&PaperId>, id: &str) -> Option<&NoteSnapshot> {
        if paper.is_some_and(|pid| !self.active_note_owner(pid)) { return None; }
        let owner = paper.map(PaperId::as_str).unwrap_or("");
        self.workspace_ref().notes.iter().find(|note| note.id == id && note.paper_id == owner && note.deleted_at.is_none())
    }

    /// 读取可比较的标题、正文及版本时间。
    fn inline_note_version(&self, note: &NoteSnapshot) -> WorkspaceNoteVersion {
        WorkspaceNoteVersion { title: note.title.clone(), content: self.editor_text(note), created_at: note.created_at, updated_at: note.updated_at }
    }

    /// 检查目标文献仍可接收关联笔记。
    fn active_note_owner(&self, pid: &PaperId) -> bool {
        self.workspace_ref().papers.iter().any(|paper| &paper.id == pid && paper.deleted_at.is_none())
    }

    /// 判断侧栏新笔记是否有正文待提交。
    pub(crate) fn new_paper_note_dirty(&self) -> bool {
        !self.view.new_note_content.trim().is_empty()
    }

    /// 忽略未离开原文献的选择与保存操作。
    pub(crate) fn new_note_changes_owner(&self, action: &UiAction) -> bool {
        if !self.new_paper_note_dirty() { return false; }
        let owner = self.view.new_note_paper_id.as_ref();
        match action {
            UiAction::SelectPaper(paper) => owner != paper.as_ref(),
            UiAction::Selection(SelectionAction::Paper { id, .. }) => owner != Some(id),
            UiAction::SaveNoteDrafts => false,
            _ => true,
        }
    }

    /// 按原文献归属写入新笔记，重试复用 ID。
    pub(crate) fn flush_new_paper_note(&mut self, fx: &mut DispatchEffects) -> bool {
        if !self.new_paper_note_dirty() { return true; }
        let fallback = t(self.view.language, "阅读笔记", "Reading note");
        let title = self.view.new_note_title.trim();
        let title = if title.is_empty() { fallback.to_owned() } else { title.to_owned() };
        let Some(owner) = self.view.new_note_paper_id.clone().filter(|id| self.active_note_owner(id)) else {
            fx.toast = Some(note_problem(self, &title, t(self.view.language,
                "没有找到原关联文献。", "The original paper is missing.")));
            return false;
        };
        let content = self.view.new_note_content.trim().to_owned();
        if !self.commit_new_paper_note(&owner, &title, content, fx) { return false; }
        self.view.new_note_title.clear();
        self.view.new_note_content.clear();
        self.view.new_note_paper_id = None;
        self.view.new_note_pending_id = None;
        true
    }

    /// 提交或重试同一条新增笔记。
    fn commit_new_paper_note(&mut self, owner: &PaperId, title: &str, content: String, fx: &mut DispatchEffects) -> bool {
        let at = now_millis();
        let id = self.view.new_note_pending_id.clone().unwrap_or_else(|| format!("note_{at}_{}_{}", std::process::id(), self.next_seq()));
        self.view.new_note_pending_id = Some(id.clone());
        let existing = self.workspace_ref().notes.iter().find(|note| note.id == id).cloned();
        if existing.as_ref().is_some_and(|note| note.deleted_at.is_some() || note.paper_id != owner.as_str()) {
            fx.toast = Some(note_problem(self, title, self.inline_conflict()));
            return false;
        }
        let saved = match existing {
            Some(note) if note.title == title && note.content == content => self.persist_action(fx),
            Some(mut note) => {
                note.title = title.into();
                self.set_note_text(&mut note, &content);
                note.updated_at = at.max(note.updated_at.saturating_add(1));
                self.persist_reader_note(note, fx)
            }
            None => self.persist_reader_note(new_paper_note(id, owner, title, content, at), fx),
        };
        if !saved {
            let reason = fx.toast.take().unwrap_or_else(|| self.inline_conflict().into());
            fx.toast = Some(note_problem(self, title, &reason));
        }
        saved
    }
}

/// 构造新建的 Markdown 笔记快照。
fn new_paper_note(id: String, owner: &PaperId, title: &str, content: String, at: i64) -> NoteSnapshot {
    NoteSnapshot {
        id, paper_id: owner.as_str().into(), title: title.into(), content, format: "markdown".into(),
        source_library_id: None, zotero_key: None, source_markdown: None, source_html: None, source_meta: None,
        assets: None, created_at: at, updated_at: at, deleted_at: None,
    }
}

/// 本地化失败前缀并保留笔记名称与原错误。
fn note_problem(app: &AppState, title: &str, reason: &str) -> String {
    let label = t(app.view.language, "未能保存笔记", "Could not save note");
    format!("{label} “{title}” · {reason}")
}
