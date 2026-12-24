//! 在主线程收尾并执行用户明确选择的更新操作。
use crate::live_update::Receipt;
use crate::state::{AppState, DispatchEffects};
use std::path::Path;
use std::time::Instant;

impl AppState {
    /// 阻止更新打断任务、审批与表单编辑。
    fn update_blocked(&self) -> bool {
        let view = &self.view;
        let agent = &view.agent;
        let reader = &view.reader_workbench;
        self.settings_rt.bg.in_flight > 0 || self.zotero_cloud.in_flight
            || self.agent_bridge.is_running() || agent.pending_approval.is_some()
            || agent.message_actions.edit.is_some() || !agent.draft_input.is_empty()
            || self.pending_json_restore.is_some() || self.pending_folder_import_target.is_some()
            || self.settings_rt.active_sync_plan.is_some() || self.settings_rt.active_mirror_plan.is_some()
            || self.ocr_cancel_token.is_some() || view.integrations.enrich.pdf_fetching_id.is_some()
            || !self.pending_pdf_lookup_ids().is_empty() || view.integrations.enrich.running
            || view.integrations.enrich.add_lookup_busy || view.integrations.folder_import_running
            || view.settings.sync_running || view.settings.pdf_index_running
            || view.detail_editing || view.add_dialog_open || view.new_folder_open || view.paste_dialog_open
            || view.close_confirm_open || reader.note_new_open || reader.editing_comment_id.is_some()
            || reader.tag_input_id.is_some() || !view.settings.data_dir_draft.is_empty()
    }

    /// 保存设置、阅读位置和笔记并复核关闭条件。
    fn save_before_install(&mut self, fx: &mut DispatchEffects) -> Result<(), String> {
        if self.update_blocked() { return Err("请先完成正在运行的任务、审批或编辑，再安装更新".into()); }
        if !self.flush_preferences(fx) { return Err(fx.toast.take().unwrap_or_else(|| "设置保存失败".into())); }
        self.pdf_reading.pause_when_hidden(Instant::now());
        if let Some(id) = self.active_pdf_tab().map(str::to_owned) { self.save_pdf_scroll(&id); }
        if !self.flush_note_drafts(true, fx) || self.has_note_drafts() {
            return Err(fx.toast.take().unwrap_or_else(|| "笔记尚未保存".into()));
        }
        if self.has_unsaved_library_changes() { self.retry_library_save()?; }
        if self.update_blocked() || self.has_unsaved_library_changes() || self.lifecycle.dirty || self.view.dirty {
            return Err("仍有未保存的更改或后台任务，请处理后重试".into());
        }
        Ok(())
    }

    /// 保持复核句柄直到启动或定位操作完成。
    pub(crate) fn finish_installer(&mut self, result: Result<std::fs::File, String>, fx: &mut DispatchEffects) {
        let outcome = result.and_then(|_guard| self.apply_verified_update(fx, |path| {
            std::process::Command::new(path).spawn().map(|_| ()).map_err(|e| e.to_string())
        }));
        self.view.integrations.download_busy = false;
        let msg = outcome.unwrap_or_else(|err| format!("更新未完成：{err}"));
        self.view.integrations.download_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 只有安装器启动成功才请求退出。
    fn apply_verified_update(&mut self, fx: &mut DispatchEffects, launch: impl FnOnce(&Path) -> Result<(), String>) -> Result<String, String> {
        let receipt: Receipt = self.integrations.updater.verified.clone().ok_or("尚未验证更新包")?;
        if receipt.portable() {
            self.os_launcher.reveal_in_folder(receipt.path())?;
            return Ok("已定位便携版，请关闭应用后替换原文件".into());
        }
        self.save_before_install(fx)?;
        launch(receipt.path())?;
        fx.should_quit = true;
        Ok("安装程序已启动，正在退出应用".into())
    }
}

#[cfg(test)]
#[path = "update_lifecycle_tests.rs"]
mod tests;
