//! 应用界面动作分发。

use super::{AppState, DispatchEffects};
use litboard_platform::DialogRequest;
use litboard_ui::{LibraryScope, UiAction};
#[path = "state_paper_navigation.rs"]
mod paper_navigation;
use paper_navigation::{bypass_draft_guard, leaves_paper_form};
#[path = "selection_ops.rs"]
mod selection_ops;
#[path = "search_actions.rs"]
mod search_actions;

impl AppState {
    /// 消费界面动作，并返回平台与视图副作用。
    pub fn dispatch(&mut self, action: UiAction) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        if let UiAction::Governance(litboard_ui::GovAction::RefreshPaperAttachments(id)) = &action {
            self.refresh_paper_attachment_flags(id);
            return fx;
        }
        if let UiAction::Epub { tab_id, action: litboard_ui::epub_reader::EpubAction::VisibleParagraph { chapter, para } } = &action {
            self.sync_epub_visible(tab_id, *chapter, *para);
            return fx;
        }
        if !self.guard_note_action(&action, &mut fx) { return fx; }
        let previous = self.view.active_tab_id.as_ref().filter(|id| self.view.reader_workbench.epub_views.contains_key(*id)).cloned();
        let previous_pdf = self.active_pdf_tab().map(str::to_owned);
        let layout = matches!(action, UiAction::ToggleLeftSidebar | UiAction::ToggleRightSidebar
            | UiAction::SetRightPanel(_) | UiAction::ToggleDetailSection(_));
        self.dispatch_view(action, &mut fx);
        if layout { self.save_layout(&mut fx); }
        self.finish_pdf_navigation(previous_pdf.as_deref());
        self.finish_epub_navigation(previous.as_deref());
        self.refresh_note_editors();
        self.invalidate_reader_translations();
        self.sync_auto_bib_if_needed();
        self.observe_sync_edits();
        fx
    }

    /// 在其他动作消费草稿前保存笔记。
    fn guard_note_action(&mut self, action: &UiAction, fx: &mut DispatchEffects) -> bool {
        if bypass_draft_guard(action) { return true; }
        let form_dirty = self.has_paper_form_edits();
        let leaves_form = leaves_paper_form(action);
        let include_form = form_dirty && leaves_form;
        let restoring = matches!(action, UiAction::ConfirmJsonRestore);
        let protects_form = include_form || form_dirty && restoring;
        if !self.has_note_drafts() && !protects_form {
            return true;
        }
        if restoring {
            self.cancel_json_restore();
            fx.toast = Some("恢复失败：请先保存或取消未保存的文献修改".into());
            return false;
        }
        let saved = self.flush_existing_note_drafts(include_form, fx)
            && (!leaves_form || !self.new_note_changes_owner(action) || self.flush_new_paper_note(fx));
        if !saved {
            self.restore_note_editor_after_failure();
            if matches!(action, UiAction::SavePaperEdits(_)) { self.view.detail_editing = true; }
            return false;
        }
        true
    }

    /// 分发主题、语言、设置、侧栏及集成等界面动作。
    fn dispatch_view(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::SetThemePreset(p) => self.apply_theme_preset(p, fx),
            UiAction::CycleThemePreset => self.apply_theme_preset(self.view.theme_preset.next(), fx),
            UiAction::SetAppearance(app) => self.apply_appearance(app, fx),
            UiAction::SetLanguage(lang) => self.dispatch_integ_prefs_action(
                litboard_ui::SettingsAction::SelectLanguageId(lang.tag().into()), fx,
            ),
            UiAction::OpenSettings => self.view.settings_open = true,
            UiAction::CloseSettings => self.view.settings_open = !self.save_settings_checked(fx),
            UiAction::Settings(act) => self.dispatch_settings_with_hooks(act, fx),
            UiAction::ToggleLeftSidebar => self.view.left_sidebar_collapsed = !self.view.left_sidebar_collapsed,
            UiAction::ToggleRightSidebar => self.view.right_sidebar_collapsed = !self.view.right_sidebar_collapsed,
            UiAction::ToggleDetailSection(key) => self.toggle_detail_section(key),
            UiAction::SetRightPanel(tab) => {
                self.view.right_panel = tab;
                self.view.right_sidebar_collapsed = false;
            }
            UiAction::Workspace(action) => self.dispatch_workspace(action, fx),
            UiAction::Discovery(act) => self.discovery(act, fx),
            UiAction::Integration(act) => self.dispatch_integration(act, fx),
            other => self.dispatch_selection(other, fx),
        }
    }

    /// 分发文献选择、搜索结果及检索范围操作。
    fn dispatch_selection(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::SelectScope(s) => self.select_scope(s),
            UiAction::SetStatusFilter(s) => {
                self.view.status_filter = s;
                self.rebuild_focused_library();
            }
            UiAction::SetResultView(v) => {
                self.view.result_view = v;
                self.rebuild_focused_library();
            }
            UiAction::ClearAllFilters => self.clear_filters(),
            UiAction::ToggleFulltextSearch => {
                self.view.exact_bibkeys.clear();
                self.view.fulltext_enabled = !self.view.fulltext_enabled;
                self.rebuild_focused_library();
            }
            UiAction::OpenSearchHit(hit) => self.open_search_hit(&hit, fx),
            UiAction::ShowSearchPaper(id) => self.show_search_paper(&id, fx),
            UiAction::SelectPaper(id) => self.handle_select_paper(id),
            UiAction::Selection(action) => self.dispatch_selection_action(action, fx),
            UiAction::ToggleDetailDrawer(open) => self.view.detail_drawer_open = open,
            UiAction::SearchChanged(q) => self.change_search(q),
            UiAction::SearchBibkeys(keys) => self.search_bibkeys(keys, fx),
            UiAction::SelectChartYear(year) => self.select_chart_year(year),
            other => self.dispatch_filters(other, fx),
        }
    }

    /// 应用检索词并恢复相关度优先。
    fn change_search(&mut self, query: String) {
        self.return_to_library();
        self.view.search_query = query;
        self.view.exact_bibkeys.clear();
        self.view.search_sort_override = false;
        self.rebuild_focused_library();
    }

    /// 切换文献库范围，清空目录和文献选择并刷新列表。
    fn select_scope(&mut self, scope: LibraryScope) {
        self.return_to_library();
        self.view.scope = scope;
        self.clear_folder_selection();
        self.clear_paper_selection();
        self.rebuild_focused_library();
    }

    /// 分发目录、标签及年份筛选切换动作。
    fn dispatch_filters(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::SelectFolder(f) => {
                self.return_to_library();
                self.select_single_folder(f);
            }
            UiAction::ToggleTagFilter(t) => {
                self.return_to_library();
                if self.view.scope == LibraryScope::Trash {
                    self.view.scope = LibraryScope::All;
                }
                self.view.selected_tag = (self.view.selected_tag.as_deref() != Some(t.as_str())).then_some(t);
                self.rebuild_focused_library();
            }
            UiAction::ToggleYearFilter(y) => {
                self.return_to_library();
                if self.view.scope == LibraryScope::Trash {
                    self.view.scope = LibraryScope::All;
                }
                self.view.selected_year = (self.view.selected_year != Some(y)).then_some(y);
                self.rebuild_focused_library();
            }
            other => self.dispatch_import_actions(other, fx),
        }
    }

    /// 分发文献导入、备份恢复、题录补全及新增动作。
    fn dispatch_import_actions(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::RequestImportDialog => {
                self.record_command("files:open-dialog", "{}");
                fx.file_dialog = Some(DialogRequest::OpenPapers);
            }
            UiAction::ConfirmJsonRestore => self.confirm_json_restore(fx),
            UiAction::CancelJsonRestore => self.cancel_json_restore(),
            UiAction::RequestImportFolderDialog => self.request_folder_import(self.view.selected_folder.clone(), fx),
            UiAction::DropLibraryFiles { target, paths } => self.handle_library_files(target, paths, fx),
            UiAction::QuickEnrichMetadata => self.handle_quick_enrich(fx),
            UiAction::SubmitPasteBibtex(txt) => self.handle_paste_bibtex(&txt, fx),
            UiAction::SubmitAddPaper(draft) => self.submit_add_paper_with_abstract(draft, fx),
            other => self.dispatch_library_actions(other, fx),
        }
    }

    /// 分发文献编辑、笔记与历史操作。
    fn dispatch_library_actions(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::CreateFolder { name, parent_id } => self.handle_create_folder(name, parent_id, fx),
            UiAction::MoveFolder { source_id, target_id, mode } => {
                self.handle_move_folder(&source_id, target_id.as_deref(), mode, fx);
            }
            UiAction::DeleteFolder(id) => self.handle_delete_folder(&id, fx),
            UiAction::Undo => self.handle_undo_redo(true, fx),
            UiAction::Redo => self.handle_undo_redo(false, fx),
            UiAction::SetPaperStatus(pid, st) => self.handle_set_status(&pid, st, fx),
            UiAction::SetPaperRating(pid, r) => self.handle_set_rating(&pid, r, fx),
            UiAction::TogglePaperFolder(pid, fid) => self.handle_toggle_folder(&pid, fid, fx),
            UiAction::AssignPaperToFolder(pid, fid) => self.handle_assign_folder(&pid, fid, fx),
            UiAction::SavePaperEdits(draft) => self.handle_save_edits(draft, fx),
            UiAction::SetPaperTags(id, tags) => self.handle_set_paper_tags(&id, tags, fx),
            UiAction::SaveNoteDrafts => fx.toast = Some("笔记内容已保存".into()),
            UiAction::SelectWorkbenchNote(id) => self.select_workbench_note(id),
            UiAction::CreateNote { paper_id, title, content } if self.workbench_tab(&paper_id).is_some() => {
                if self.append_reader_block(&paper_id, None, content, title, true, fx) {
                    fx.toast = Some("已新建阅读笔记".into());
                }
            }
            UiAction::CreateNote { paper_id, title, content } => self.handle_create_note(paper_id, title, content, fx),
            UiAction::ConfirmDeletePaper(id) => self.handle_soft_delete(&id, fx),
            UiAction::RestorePaper(id) => self.handle_restore_paper(&id, fx),
            UiAction::PurgePaper(id) => self.handle_purge_paper(&id, fx),
            other => self.dispatch_export_actions(other, fx),
        }
    }

    /// 分发同步检查、导出预览、引文复制及更新检查。
    fn dispatch_export_actions(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::TriggerSyncCheck => self.trigger_sync_check(fx),
            UiAction::SelectExportFormat(fmt) => self.refresh_export_preview(fmt),
            UiAction::ExecuteExport(fmt) => self.execute_export(fmt, fx),
            UiAction::CopyCitation(citekey) => self.copy_text_effect("clipboard:write-text", citekey, fx),
            UiAction::CopyFormattedCitation(pid, style) => self.copy_formatted_citation(&pid, style, fx),
            UiAction::CheckUpdates => self.run_update_check(fx),
            UiAction::LoadDemoData => self.handle_load_demo(fx),
            other => self.dispatch_reader_navigation(other, fx),
        }
    }

    /// 有云同步配置时切换启停同步，否则提示本地同步状态。
    fn trigger_sync_check(&mut self, fx: &mut DispatchEffects) {
        if crate::settings_webdav::build_webdav_options(&self.settings, self.credentials.as_ref()).is_err() {
            self.view.sync_status = "本地 SQLite WAL 已同步".into();
            fx.toast = Some(self.view.sync_status.clone());
        } else if self.view.settings.sync_running {
            self.dispatch_cloud_settings_action(litboard_ui::SettingsAction::StopSync, fx);
        } else {
            self.spawn_run_sync(false);
            fx.toast = Some("已启动后台云同步…".into());
        }
    }

    /// 分发阅读器打开关闭、翻页、搜索及其他阅读动作。
    fn dispatch_reader_navigation(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::OpenPaperReader(pid) => {
                self.open_paper_reader(&pid, fx);
                self.on_reader_opened(&pid);
            }
            UiAction::SelectTab(Some(id)) => self.focus_workspace_tab(&litboard_ui::WorkspaceTab::Reader(id)),
            UiAction::SelectTab(None) => self.return_to_library(),
            UiAction::CloseReaderTab(id) => self.close_workspace_tab(&litboard_ui::WorkspaceTab::Reader(id), fx),
            UiAction::ReaderPrevPage(id) => {
                self.step_reader_page(&id, -1);
                self.after_reader_page_changed(&id);
            }
            UiAction::ReaderNextPage(id) => {
                self.step_reader_page(&id, 1);
                self.after_reader_page_changed(&id);
            }
            UiAction::ReaderSearch(id, q) => self.search_in_reader(&id, &q),
            UiAction::Reader(act) => self.dispatch_reader(act, fx),
            other => self.dispatch_workbench_actions(other, fx),
        }
    }

    /// 分发助手会话、文献治理及应用退出确认动作。
    fn dispatch_workbench_actions(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::CreateAgentSession => self.create_agent_session(fx),
            UiAction::SelectAgentSession(id) => self.select_agent_session(&id),
            UiAction::SendAgentPrompt(prompt) => self.send_agent_prompt(&prompt, fx),
            UiAction::RequestAgentAttachmentDialog => fx.open_agent_attach_dialog = true,
            UiAction::AttachAgentPaths(paths) => self.attach_agent_paths(&paths, fx),
            UiAction::RemovePendingAgentAttachment(idx) => self.remove_pending_agent_attachment(idx),
            UiAction::CycleAgentPermissionMode => self.cycle_agent_permission(),
            UiAction::Agent(cmd) => self.dispatch_agent_action(cmd, fx),
            UiAction::Governance(act) => self.dispatch_governance(act, fx),
            UiAction::ConfirmQuit => self.confirm_quit(fx),
            UiAction::CancelQuit => { self.lifecycle.cancel_close(); self.view.close_confirm_open = false; self.view.close_notice = None; }
            UiAction::ReloadLibrary => self.handle_reload_library(false, fx),
            UiAction::ConfirmReloadLibrary => self.handle_reload_library(true, fx),
            UiAction::CancelReloadLibrary => self.view.reload_confirm_open = false,
            other => self.dispatch_p1_or_attachment(other, fx),
        }
    }

    /// 记录强制退出确认，关闭提示并设置退出效果。
    fn confirm_quit(&mut self, fx: &mut DispatchEffects) {
        self.housekeeping.force_quit_confirmed = true;
        self.lifecycle.confirm_discard();
        self.view.dirty = false;
        self.view.close_confirm_open = false;
        self.view.close_notice = None;
        fx.should_quit = true;
    }
}
