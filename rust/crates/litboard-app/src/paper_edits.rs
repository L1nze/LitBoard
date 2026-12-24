//! 规范化文献编辑表单。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{NoteSnapshot, PaperSnapshot, normalize_paper, normalize_workspace, parse_creator_name};
use litboard_types::PaperId;
use litboard_ui::EditPaperDraft;

#[path = "paper_form_merge.rs"]
mod merge;

impl AppState {
    /// 校验并保存完整编辑表单与笔记。
    pub(crate) fn handle_save_edits(&mut self, draft: EditPaperDraft, fx: &mut DispatchEffects) {
        let Some(pid) = draft.paper_id.clone() else { return };
        if self.view.edit_draft != draft && let Some(current) = self.find_paper_clone(&pid)
            && !self.validate_edit(&current, &draft, fx)
        {
            return;
        }
        if self.view.edit_draft.paper_id.as_ref() != Some(&pid) {
            self.view.cancel_inline_edit();
        }
        self.view.edit_draft = draft;
        self.view.detail_editing = true;
        if !self.commit_active_paper_form(&pid, fx) { return; }
        self.view.cancel_inline_edit();
        fx.toast = Some("文献信息已保存".into());
    }

    /// 保存当前文献草稿，失败时保留可重试状态。
    pub(crate) fn flush_paper_form(&mut self, fx: &mut DispatchEffects) -> bool {
        self.view.paper_edit_input_at = None;
        if !self.has_paper_form_edits() { return true; }
        let Some(pid) = self.view.edit_draft.paper_id.clone() else { return true };
        if self.commit_active_paper_form(&pid, fx) { return true; }
        let title = self.view.paper_edit_source.as_ref().map(|base| base.title.as_str())
            .filter(|title| !title.trim().is_empty()).unwrap_or(pid.as_str());
        let reason = fx.toast.take().unwrap_or_else(|| "草稿尚未写入文献库。".into());
        let message = self.workspace_message(
            &format!("「{title}」无法保存。{reason}"),
            &format!("Could not save “{title}”. {reason}"),
        );
        self.view.status_banner = Some(message.clone());
        fx.toast = Some(message);
        false
    }

    /// 只把用户填写的未提交字段视为草稿。
    pub(crate) fn has_paper_form_edits(&self) -> bool {
        self.view.detail_editing && self.view.paper_edit_base.as_ref()
            .is_some_and(|base| merge::input_changed(&self.view.edit_draft, base))
    }

    /// 核对字段与笔记，再提交有实际变化的项。
    fn commit_active_paper_form(&mut self, pid: &PaperId, fx: &mut DispatchEffects) -> bool {
        let Some(paper) = self.find_paper_clone(pid).filter(|paper| paper.deleted_at.is_none()) else {
            fx.toast = Some("文献已删除或进入回收站。".into());
            return false;
        };
        let actual = paper_form_fields(&paper);
        let baselines = self.view.paper_edit_base.as_ref().zip(self.view.paper_edit_source.as_ref());
        let Ok(merged) = merge::merge_fields(&self.view.edit_draft, &actual, baselines).map_err(|field| {
            fx.toast = Some(format!("保存冲突。其他位置已修改{field}，草稿仍保留。"));
        }) else { return false };
        if actual != merged && !self.validate_edit(&paper, &merged, fx) { return false; }
        let content = self.view.edit_draft.notes.clone();
        let Ok(note) = self.prepare_form_note(pid, &content, fx) else { return false };
        let changed = changed_paper(paper, &actual, &merged);
        if (changed.is_some() || note.is_some()) && !self.persist_paper_and_note(pid, changed, note, fx) {
            return false;
        }
        self.rebase_paper_form(pid);
        true
    }

    /// 更新保存基线，保留正在输入的格式。
    fn rebase_paper_form(&mut self, pid: &PaperId) {
        if let Some(paper) = self.workspace_ref().papers.iter().find(|paper| &paper.id == pid) {
            let committed = paper_form_fields(paper);
            if let Some(base) = self.view.paper_edit_base.as_ref() {
                merge::refresh_untouched_fields(&mut self.view.edit_draft, base, &committed);
            }
            self.view.paper_edit_source = Some(committed);
        }
        self.rebase_form_note(pid);
        self.view.paper_edit_base = Some(self.view.edit_draft.clone());
    }

    /// 文献和笔记共同提交并合为一次撤销记录。
    pub(crate) fn persist_paper_and_note(
        &mut self, pid: &PaperId, paper: Option<PaperSnapshot>, note: Option<NoteSnapshot>, fx: &mut DispatchEffects,
    ) -> bool {
        if let Some(library) = &mut self.library {
            if let Err(error) = library.save_paper_form(pid.as_str(), paper, note) {
                fx.toast = Some(self.report_library_error("保存", error));
                return false;
            }
            let (undo, redo) = library.history_flags();
            self.sync_undo_flags(undo, redo);
        } else {
            self.with_history_group("edit_paper", |app| {
                if let Some(paper) = paper { app.upsert_paper_quiet(paper); }
                if let Some(note) = note { app.upsert_note_quiet(note); }
                app.memory_ws = normalize_workspace(app.memory_ws.clone());
                app.mark_memory_dirty();
            });
        }
        self.rebuild_projection();
        true
    }

    /// 检查必填标题及引用键冲突。
    fn validate_edit(&self, paper: &PaperSnapshot, draft: &EditPaperDraft, fx: &mut DispatchEffects) -> bool {
        if draft.title.trim().is_empty() {
            fx.toast = Some("标题不能为空".into());
            return false;
        }
        let new_key = draft.citekey.trim();
        if !new_key.is_empty() && !new_key.eq_ignore_ascii_case(&paper.key) && self.has_citekey_conflict(&paper.id, new_key) {
            fx.toast = Some(format!("citekey 已被其他文献使用：{new_key}"));
            return false;
        }
        true
    }

    /// 检查引用键冲突，含回收站。
    fn has_citekey_conflict(&self, self_id: &PaperId, citekey: &str) -> bool {
        self.workspace_ref().papers.iter().any(|other| {
            &other.id != self_id && other.key.eq_ignore_ascii_case(citekey)
        })
    }
}

/// 读取与表单一致的权威字段投影。
fn paper_form_fields(paper: &PaperSnapshot) -> EditPaperDraft {
    EditPaperDraft::from_paper_row(&crate::projection::project_paper_row(paper))
}

/// 忽略归一后没有变化的题录。
fn changed_paper(mut paper: PaperSnapshot, actual: &EditPaperDraft, merged: &EditPaperDraft) -> Option<PaperSnapshot> {
    if actual == merged { return None; }
    let before = paper.clone();
    apply_edit_draft_fields(&mut paper, actual, merged);
    if paper == before { return None; }
    paper.updated_at = now_millis().max(before.updated_at.saturating_add(1));
    Some(paper)
}

/// 将编辑字段写入文献并执行规范化。
fn apply_edit_draft_fields(paper: &mut PaperSnapshot, current: &EditPaperDraft, draft: &EditPaperDraft) {
    if draft.title != current.title { paper.title = draft.title.trim().to_owned(); }
    if draft.authors != current.authors || draft.year != current.year { apply_authors_and_year(paper, draft); }
    apply_publication_fields(paper, current, draft);
    if draft.doi != current.doi { paper.doi = draft.doi.trim().to_owned(); }
    if draft.url != current.url { paper.url = draft.url.trim().to_owned(); }
    if draft.abstract_text != current.abstract_text { paper.abstract_text = draft.abstract_text.trim().to_owned(); }
    if draft.tags != current.tags { paper.tags = split_list(&draft.tags); }
    if draft.citekey != current.citekey {
        let key = draft.citekey.trim();
        if key != paper.key {
            paper.key = key.to_owned();
            paper.key_pinned = !key.is_empty();
        }
    }
    normalize_paper(paper);
}

/// 只在作者或年份实际修改时同步权威投影，保留编辑者和完整日期。
fn apply_authors_and_year(paper: &mut PaperSnapshot, draft: &EditPaperDraft) {
    let authors = split_author_input(&draft.authors);
    if authors != paper.authors {
        paper.creators.retain(|c| c.creator_type != "author");
        paper
            .creators
            .extend(authors.iter().filter_map(|a| parse_creator_name(a)));
        paper.authors = authors;
    }
    let next_year = draft.year.trim().parse::<i64>().ok();
    if next_year != paper.year {
        paper.year = next_year;
        paper.date = next_year.map(|y| y.to_string()).unwrap_or_default();
    }
}

/// 修改期刊时清除旧分区，避免显示上一期刊的评级。
fn apply_publication_fields(paper: &mut PaperSnapshot, current: &EditPaperDraft, draft: &EditPaperDraft) {
    if draft.entry_type != current.entry_type {
        let kind = draft.entry_type.trim();
        paper.entry_type = if kind.is_empty() { "article" } else { kind }.into();
    }
    if draft.venue != current.venue {
        let venue = draft.venue.trim();
        if venue.to_lowercase() != paper.venue.trim().to_lowercase() {
            paper.journal_rank = None;
            paper.journal_rank_checked_at = None;
        }
        paper.venue = venue.to_owned();
    }
    macro_rules! update {
        ($($field:ident),+) => { $(
            if draft.$field != current.$field { paper.$field = draft.$field.trim().to_owned(); }
        )+ };
    }
    update!(volume, issue, pages, language, publisher, issn, isbn);
}

/// 作者以分号或换行分组，逗号用于姓、名格式。
pub(super) fn split_author_input(raw: &str) -> Vec<String> {
    raw.split([';', '；', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// 标签按逗号或分号拆分。
pub(super) fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
