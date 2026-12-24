//! 文献库治理专属动作路由。

use crate::governance_scan::scan_author_groups;
use crate::state::{AppState, DispatchEffects};
use litboard_ui::GovAction;

impl AppState {
    /// 将治理动作分发到相应的局部操作。
    pub(crate) fn dispatch_governance(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        if is_grouped_action(&action) {
            self.with_history_group("library_governance", |app| {
                app.dispatch_governance_inner(action, fx)
            });
        } else {
            self.dispatch_governance_inner(action, fx);
        }
    }

    /// 分发文献勾选、批量编辑、归档和删除等治理动作。
    fn dispatch_governance_inner(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        match action {
            GovAction::ToggleCheckPaper(id) => self.toggle_check_paper(id),
            GovAction::SelectAllVisible => {
                self.view.folder_has_focus = false;
                self.view.gov.checked_ids = self
                    .view
                    .visible_papers
                    .iter()
                    .map(|p| p.id.clone())
                    .collect()
            }
            GovAction::ClearChecked => self.clear_paper_selection(),
            GovAction::BulkAddTag(tag) => self.handle_bulk_add_tag(&tag, fx),
            GovAction::BulkAddToFolder(fid) => self.handle_bulk_add_folder(&fid, fx),
            GovAction::ApplyBulkEdit(draft) => self.handle_apply_bulk_edit(draft, fx),
            GovAction::BulkExport(fmt) => self.handle_bulk_export(fmt, fx),
            GovAction::BulkSoftDelete => self.handle_bulk_soft_delete(fx),
            GovAction::BulkRestore => self.handle_bulk_restore(fx),
            GovAction::BulkPurge => self.handle_bulk_purge(fx),
            GovAction::RequestDelete {
                paper_id,
                permanent,
            } => self.request_paper_delete(paper_id, permanent),
            other => self.dispatch_frozen_papers(other, fx),
        }
    }

    /// 分发使用冻结目标的文献和附件操作。
    fn dispatch_frozen_papers(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        match action {
            GovAction::BeginPaperEdit { ids, field } => self.begin_paper_edit(&ids, field),
            GovAction::ReviewPaperChange { ids, change } => self.review_paper_change(ids, change),
            GovAction::ApplyPaperChange { ids, change } => self.apply_paper_change(&ids, change, fx),
            GovAction::RequestDeletePapers { ids, permanent } => self.request_delete_targets(&ids, permanent),
            GovAction::ConfirmDeletePapers { ids, permanent } => self.confirm_delete_targets(&ids, permanent, fx),
            GovAction::CreatePaperFolder { paper_id, parent_id, name } => self.handle_create_paper_folder(&paper_id, &name, &parent_id, fx),
            GovAction::OpenPaperWebLink(url) => {
                if litboard_platform::open_external_url(&url).is_err() {
                    fx.toast = Some("无法打开该网页链接".into());
                }
            }
            GovAction::RequestAttachmentRemove { paper_id, attachment_id } => self.request_attachment_remove(paper_id, attachment_id),
            GovAction::RequestPaperRename { paper_id, attachment_id } => self.request_pdf_rename(&[paper_id], Some(&attachment_id), fx),
            GovAction::RequestBulkPdfRename(ids) => self.request_pdf_rename(&ids, None, fx),
            GovAction::ConfirmPaperRename { sources, template } => self.apply_pdf_renames(&sources, &template, fx),
            other => self.dispatch_organize(other, fx),
        }
    }

    /// 分发去重、作者合并、目录及标签整理动作。
    fn dispatch_organize(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        match action {
            GovAction::OpenDedupe => self.handle_open_dedupe(),
            GovAction::MergeDedupeGroup { keep_id, dup_ids } => {
                self.handle_merge_dedupe_group(&keep_id, &dup_ids, fx)
            }
            GovAction::MergeAllDedupe => self.handle_merge_all_dedupe(fx),
            GovAction::OpenAuthorMerge => {
                self.view.gov.author_groups = scan_author_groups(self.workspace_ref());
                self.view.gov.author_merge_open = true;
            }
            GovAction::MergeAuthors {
                variants,
                canonical,
            } => self.handle_merge_authors(&variants, &canonical, fx),
            GovAction::RenameFolder { id, name } => self.handle_rename_folder(&id, &name, fx),
            GovAction::OpenTagManager => self.view.gov.tag_manager_open = true,
            GovAction::RenameTag { from, to } => self.handle_rename_tag(&from, &to, fx),
            GovAction::MergeTags { sources, target } => {
                self.handle_merge_tags(&sources, &target, fx)
            }
            GovAction::SetTagColor { tag, color_hex } => {
                self.handle_set_tag_color(&tag, color_hex, fx)
            }
            GovAction::DeleteTag(tag) => self.handle_delete_tag(&tag, fx),
            other => self.dispatch_extra_governance(other, fx),
        }
    }

    /// 分发关联文献、通知、保存搜索及附件重命名等动作。
    fn dispatch_extra_governance(&mut self, action: GovAction, fx: &mut DispatchEffects) {
        match action {
            GovAction::LinkRelatedPaper {
                source_id,
                target_id,
            } => self.handle_link_related(&source_id, &target_id, true, fx),
            GovAction::UnlinkRelatedPaper {
                source_id,
                target_id,
            } => self.handle_link_related(&source_id, &target_id, false, fx),
            GovAction::CopyIssue(msg) => self.copy_text_effect("issues:copy", msg, fx),
            GovAction::ClearIssues => {
                self.view.gov.issues.clear();
                fx.toast = Some("已清空通知中心".into());
            }
            GovAction::SaveCurrentSearch { name, query } => {
                self.handle_save_current_search(&name, &query, fx)
            }
            GovAction::DeleteSavedSearch(id) => self.handle_delete_saved_search(&id, fx),
            GovAction::BulkRenamePdfs { template } => self.handle_bulk_rename_pdfs(&template, fx),
            GovAction::ClearAllData => self.handle_clear_all_data(fx),
            _ => unreachable!("extra governance route"),
        }
    }
}

/// 每个纯数据库治理动作有独立的历史范围。
fn is_grouped_action(action: &GovAction) -> bool {
    matches!(
        action,
        GovAction::BulkAddTag(_)
            | GovAction::BulkAddToFolder(_)
            | GovAction::ApplyBulkEdit(_)
            | GovAction::BulkSoftDelete
            | GovAction::BulkRestore
            | GovAction::MergeDedupeGroup { .. }
            | GovAction::MergeAllDedupe
            | GovAction::MergeAuthors { .. }
            | GovAction::RenameTag { .. }
            | GovAction::MergeTags { .. }
            | GovAction::DeleteTag(_)
            | GovAction::LinkRelatedPaper { .. }
            | GovAction::UnlinkRelatedPaper { .. }
    )
}

impl AppState {
    /// 收集一次动作的历史，保存失败同样保留完整撤销项。
    pub(crate) fn with_history_group(&mut self, label: &str, action: impl FnOnce(&mut Self)) {
        if let Some(svc) = &mut self.library {
            svc.begin_history_group();
            action(self);
            let svc = self.library.as_mut().expect("group keeps library open");
            svc.finish_history_group(label);
            let (undo, redo) = svc.history_flags();
            self.sync_undo_flags(undo, redo);
        } else {
            self.with_memory_history_group(action);
        }
    }

    /// 将内存文献库变更合并为单个撤销记录。
    fn with_memory_history_group(&mut self, action: impl FnOnce(&mut Self)) {
        let before = self.memory_ws.clone();
        self.memory_history_group = true;
        action(self);
        self.memory_history_group = false;
        if before != self.memory_ws {
            self.memory_undo.push(before);
            self.memory_redo.clear();
        }
        self.sync_undo_flags(!self.memory_undo.is_empty(), !self.memory_redo.is_empty());
    }
}
