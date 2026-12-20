//! 文献库治理动作分发、多选批量操作、通知中心与批量 SQLite 落盘辅助实现。

use crate::actions_library::now_millis;
use crate::governance_merge::{apply_bulk_draft_to_paper, parse_csv_tokens};
use crate::governance_scan::scan_author_groups;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::export_papers_text;
use litboard_model::{
    NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, normalize_paper, normalize_workspace,
};
use litboard_types::PaperId;
use litboard_ui::{BulkEditDraft, ExportFormat, GovAction, IssueItemView};

const MAX_ISSUES: usize = 20;

impl AppState {
    /// 记录错误或警告到通知中心（最多保留最近 20 条，最新在前）。
    pub fn push_issue(&mut self, level: &str, message: impl Into<String>) {
        let id = self.next_seq();
        let secs = (now_millis() / 1000) % 86_400;
        let time_label = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
        self.view.gov.issues.insert(
            0,
            IssueItemView { id, level: level.to_owned(), message: message.into(), time_label },
        );
        self.view.gov.issues.truncate(MAX_ISSUES);
    }

    /// 分发全部文献库治理与批量操作动作。
    pub(crate) fn dispatch_governance(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        match action {
            GovAction::ToggleCheckPaper(id) => self.toggle_check_paper(id),
            GovAction::SelectAllVisible => {
                self.view.gov.checked_ids = self.view.visible_papers.iter().map(|p| p.id.clone()).collect();
            }
            GovAction::ClearChecked => self.view.gov.checked_ids.clear(),
            GovAction::BulkAddTag(tag) => self.handle_bulk_add_tag(&tag, fx),
            GovAction::BulkAddToFolder(fid) => self.handle_bulk_add_folder(&fid, fx),
            GovAction::ApplyBulkEdit(draft) => self.handle_apply_bulk_edit(draft, fx),
            GovAction::BulkExport(fmt) => self.handle_bulk_export(fmt, fx),
            GovAction::BulkSoftDelete => self.handle_bulk_soft_delete(fx),
            GovAction::BulkRestore => self.handle_bulk_restore(fx),
            GovAction::BulkPurge => self.handle_bulk_purge(fx),
            GovAction::OpenDedupe => self.handle_open_dedupe(),
            GovAction::MergeDedupeGroup { keep_id, dup_ids } => {
                self.handle_merge_dedupe_group(&keep_id, &dup_ids, fx);
            }
            GovAction::MergeAllDedupe => self.handle_merge_all_dedupe(fx),
            GovAction::OpenAuthorMerge => {
                self.view.gov.author_groups = scan_author_groups(self.workspace_ref());
                self.view.gov.author_merge_open = true;
            }
            GovAction::MergeAuthors { variants, canonical } => {
                self.handle_merge_authors(&variants, &canonical, fx);
            }
            GovAction::OpenTagManager => self.view.gov.tag_manager_open = true,
            GovAction::RenameTag { from, to } => self.handle_rename_tag(&from, &to, fx),
            GovAction::MergeTags { sources, target } => self.handle_merge_tags(&sources, &target, fx),
            GovAction::SetTagColor { tag, color_hex } => self.handle_set_tag_color(&tag, color_hex, fx),
            GovAction::DeleteTag(tag) => self.handle_delete_tag(&tag, fx),
            GovAction::LinkRelatedPaper { source_id, target_id } => {
                self.handle_link_related(&source_id, &target_id, true, fx);
            }
            GovAction::UnlinkRelatedPaper { source_id, target_id } => {
                self.handle_link_related(&source_id, &target_id, false, fx);
            }
            GovAction::CopyIssue(msg) => self.copy_text_effect("issues:copy", msg, fx),
            GovAction::ClearIssues => { self.view.gov.issues.clear(); fx.toast = Some("已清空通知中心".into()); }
            GovAction::SaveCurrentSearch { name, query } => self.handle_save_current_search(&name, &query, fx),
            GovAction::DeleteSavedSearch(id) => self.handle_delete_saved_search(&id, fx),
            GovAction::BulkRenamePdfs { template } => self.handle_bulk_rename_pdfs(&template, fx),
            GovAction::ClearAllData => self.handle_clear_all_data(fx),
        }
    }

    /// 切换单篇文献的批量勾选状态。
    fn toggle_check_paper(&mut self, id: PaperId) {
        if !self.view.gov.checked_ids.remove(&id) {
            self.view.gov.checked_ids.insert(id);
        }
    }

    /// 批量向已选文献追加单个标签并持久化。
    fn handle_bulk_add_tag(&mut self, tag: &str, fx: &mut DispatchEffects) {
        let clean = tag.trim();
        if clean.is_empty() {
            return;
        }
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut modified = 0usize;
        for pid in ids {
            let Some(mut p) = self.find_paper_clone(&pid) else { continue };
            if !p.tags.iter().any(|t| t == clean) {
                p.tags.push(clean.to_owned());
                p.updated_at = now;
                normalize_paper(&mut p);
                self.upsert_paper_quiet(p);
                modified += 1;
            }
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("已为 {modified} 篇文献添加标签「{clean}」"));
    }

    /// 批量将已选文献移入指定文件夹并持久化。
    fn handle_bulk_add_folder(&mut self, folder_id: &str, fx: &mut DispatchEffects) {
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut modified = 0usize;
        for pid in ids {
            let Some(mut p) = self.find_paper_clone(&pid) else { continue };
            if !p.folder_ids.iter().any(|f| f == folder_id) {
                p.folder_ids.push(folder_id.to_owned());
                p.updated_at = now;
                self.upsert_paper_quiet(p);
                modified += 1;
            }
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("已将 {modified} 篇文献加入目标文件夹"));
    }

    /// 批量编辑已选文献的状态、年份、期刊、评分与增删标签并持久化。
    fn handle_apply_bulk_edit(&mut self, draft: BulkEditDraft, fx: &mut DispatchEffects) {
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        if ids.is_empty() {
            self.push_issue("warn", "批量编辑未执行：尚未勾选文献");
            return;
        }
        let add_tags = parse_csv_tokens(&draft.add_tags);
        let remove_tags = parse_csv_tokens(&draft.remove_tags);
        let parsed_year = draft.year.trim().parse::<i64>().ok();
        let now = now_millis();
        let mut count = 0usize;
        for pid in ids {
            let Some(mut p) = self.find_paper_clone(&pid) else { continue };
            apply_bulk_draft_to_paper(&mut p, &draft, parsed_year, &add_tags, &remove_tags, now);
            self.upsert_paper_quiet(p);
            count += 1;
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("批量编辑完成：已更新 {count} 篇文献"));
    }

    /// 批量导出已勾选文献为 BibTeX / RIS / CSV 等格式并复制到剪贴板。
    fn handle_bulk_export(&mut self, fmt: ExportFormat, fx: &mut DispatchEffects) {
        let selected: Vec<PaperSnapshot> = self
            .workspace_ref().papers.iter()
            .filter(|p| self.view.gov.checked_ids.contains(&p.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            self.push_issue("warn", "批量导出未命中已勾选文献");
            return;
        }
        let text = export_papers_text(&selected, fmt);
        self.view.export_format = fmt;
        self.view.export_preview = text.chars().take(1200).collect();
        self.copy_text_effect("library:bulk-export", text, fx);
    }

    /// 批量软删除已勾选文献至回收站并持久化。
    fn handle_bulk_soft_delete(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut count = 0usize;
        for pid in ids {
            if self.soft_delete_quiet(&pid, now) {
                count += 1;
            }
        }
        self.view.gov.checked_ids.clear();
        self.flush_and_rebuild();
        fx.toast = Some(format!("已批量移入回收站：{count} 篇"));
    }

    /// 回收站内批量恢复已勾选文献并持久化。
    fn handle_bulk_restore(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut count = 0usize;
        for pid in ids {
            let Some(mut p) = self.find_paper_clone(&pid) else { continue };
            if p.deleted_at.is_some() {
                p.deleted_at = None;
                p.updated_at = now;
                self.upsert_paper_quiet(p);
                count += 1;
            }
        }
        self.view.gov.checked_ids.clear();
        self.flush_and_rebuild();
        fx.toast = Some(format!("已批量恢复 {count} 篇文献"));
    }

    /// 回收站内批量彻底永久删除已勾选文献。
    fn handle_bulk_purge(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let mut count = 0usize;
        for pid in ids {
            if let Some(svc) = &mut self.library {
                if svc.permanent_delete_paper(pid.as_str()).is_ok() {
                    count += 1;
                }
            } else {
                let before = self.memory_ws.papers.len();
                self.memory_ws.papers.retain(|p| p.id != pid);
                self.memory_ws.notes.retain(|n| n.paper_id != pid.as_str());
                if self.memory_ws.papers.len() < before {
                    count += 1;
                }
                self.mark_memory_dirty();
            }
        }
        self.view.gov.checked_ids.clear();
        self.rebuild_projection();
        fx.toast = Some(format!("已批量彻底删除 {count} 篇文献"));
    }

    /// 克隆指定 ID 的文献快照。
    pub(crate) fn find_paper_clone(&self, pid: &PaperId) -> Option<PaperSnapshot> {
        self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned()
    }

    /// 静默写入单篇文献（不立即重建投影，由批尾统一 `flush_and_rebuild`）。
    pub(crate) fn upsert_paper_quiet(&mut self, paper: PaperSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_paper(paper);
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.papers.iter_mut().find(|p| p.id == paper.id) {
                *slot = paper;
            } else {
                self.memory_ws.papers.push(paper);
            }
            self.mark_memory_dirty();
        }
    }

    /// 静默写入单条独立笔记。
    pub(crate) fn upsert_note_quiet(&mut self, note: NoteSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
        } else if let Some(slot) = self.memory_ws.notes.iter_mut().find(|n| n.id == note.id) {
            *slot = note;
        } else {
            self.memory_ws.notes.push(note);
        }
    }

    /// 静默软删除单篇文献。
    pub(crate) fn soft_delete_quiet(&mut self, pid: &PaperId, now: i64) -> bool {
        if let Some(svc) = &mut self.library {
            let ok = svc.soft_delete_paper(pid.as_str(), now);
            if ok { self.sync_undo_flags(true, false); }
            ok
        } else if self.memory_ws.papers.iter().any(|p| &p.id == pid) {
            self.push_memory_undo();
            if let Some(p) = self.memory_ws.papers.iter_mut().find(|p| &p.id == pid) {
                p.deleted_at = Some(now);
                p.updated_at = now;
            }
            self.mark_memory_dirty();
            true
        } else {
            false
        }
    }

    /// 静默写入标签颜色记录。
    pub(crate) fn set_tag_color_quiet(&mut self, record: TagColorRecordSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.set_tag_color(record);
        } else {
            if let Some(slot) = self.memory_ws.tag_color_records.iter_mut().find(|r| r.tag == record.tag) {
                *slot = record;
            } else {
                self.memory_ws.tag_color_records.push(record);
            }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
    }

    /// 统一刷盘至 SQLite 并重建 UI 投影。
    pub(crate) fn flush_and_rebuild(&mut self) {
        if let Some(svc) = &mut self.library {
            if let Err(err) = svc.save_incremental() {
                self.push_issue("error", format!("SQLite 持久化失败：{err}"));
            }
        } else {
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
        }
        self.rebuild_projection();
    }
}
