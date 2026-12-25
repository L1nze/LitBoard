//! 检查整组窗口的草稿并安全提交退出会话。

use super::LitBoardApp;
use crate::state::DispatchEffects;
use litboard_platform::CloseDecision;
use litboard_ui::{UiAction, WorkspaceTab};
use std::time::Instant;

impl LitBoardApp {
    /// 启动取消或整应用退出时安全提交全部工作区窗口。
    pub fn close_all_workspaces(&mut self) -> bool {
        self.request_workspace_quit().should_quit
    }

    /// 退出整个应用时沿用逐窗和全局保护。
    pub(super) fn request_workspace_quit(&mut self) -> DispatchEffects {
        self.windows.session.quit_all = true;
        let allow = self.flush_all_workspaces() && self.finish_workspace_exit();
        DispatchEffects { should_quit: allow, ..DispatchEffects::default() }
    }

    /// 尝试保存每个窗口并汇总未解决的错误。
    fn flush_all_workspaces(&mut self) -> bool {
        let source = self.windows.mounted;
        let ids: Vec<_> = self.windows.entries.keys().copied().collect();
        let mut errors = Vec::new();
        for id in ids {
            self.mount_workspace_window(id);
            match self.flush_mounted_workspace() {
                Ok(()) => self.clear_workspace_close_notice(),
                Err(error) => errors.push(self.window_close_error(id, &error)),
            }
        }
        self.mount_workspace_window(source);
        if errors.is_empty() { true } else { self.block_workspace_close(Some(errors.join("\n\n"))) }
    }

    /// 明确放弃草稿后仍保留可保存的工作区。
    pub(super) fn confirm_workspace_quit(&mut self) -> DispatchEffects {
        if self.confirm_workspace_session(None) {
            self.clear_workspace_close_notice();
            self.state.dispatch(UiAction::ConfirmQuit)
        } else { DispatchEffects::default() }
    }

    /// 冲刷子窗口并保留其他窗口的布局。
    pub(in crate::runner) fn close_workspace_only(&mut self) -> bool {
        let id = self.windows.mounted;
        if let Err(error) = self.flush_mounted_workspace() {
            return self.block_workspace_close(Some(self.window_close_error(id, &error)));
        }
        let saved = self.flush_workspace_session(Some(id));
        if saved { self.clear_workspace_close_notice(); }
        saved
    }

    /// 关闭子窗前保存剩余窗口的工作区。
    pub(super) fn confirm_workspace_only(&mut self) -> bool {
        let saved = self.confirm_workspace_session(Some(self.windows.mounted));
        if saved { self.clear_workspace_close_notice(); }
        saved
    }

    /// 保存末窗并检查同步、导入及演示会话。
    pub(in crate::runner) fn close_last_workspace(&mut self) -> bool {
        let id = self.windows.mounted;
        if !self.state.housekeeping.force_quit_confirmed && let Err(error) = self.flush_mounted_workspace() {
            return self.block_workspace_close(Some(self.window_close_error(id, &error)));
        }
        self.finish_workspace_exit()
    }

    /// 检查全局任务并持久化工作区布局。
    fn finish_workspace_exit(&mut self) -> bool {
        if !self.state.housekeeping.force_quit_confirmed {
            if self.state.settings_rt.bg.in_flight > 0 || self.state.view.integrations.folder_import_running
                || self.state.zotero_cloud.in_flight
            { return self.block_workspace_close(None); }
            if self.state.library.is_none() && self.state.lifecycle.on_close_requested() == CloseDecision::ConfirmDiscard {
                let message = self.state.workspace_message(
                    "当前演示数据只在本次运行中保留。退出将清理临时副本，源文件仍在原处。",
                    "Demo changes last for this session. Quitting clears temporary copies and keeps source files.",
                );
                return self.block_workspace_close(Some(message));
            }
        }
        let saved = self.flush_workspace_session(None);
        if saved { self.clear_workspace_close_notice(); }
        saved
    }

    /// 允许明确放弃已经提示过的工作区写入。
    fn confirm_workspace_session(&mut self, closing: Option<u64>) -> bool {
        if self.windows.session.save_failed_window == Some(self.windows.mounted) { return true; }
        let previous = self.state.view.close_notice.clone();
        if self.flush_workspace_session(closing) { return true; }
        if let Some(previous) = previous && let Some(current) = &mut self.state.view.close_notice {
            *current = format!("{previous}\n\n{current}");
        }
        false
    }

    /// 自动保存当前窗的表单、笔记、偏好和阅读位置。
    fn flush_mounted_workspace(&mut self) -> Result<(), String> {
        let mut fx = DispatchEffects::default();
        if !self.flush_window_drafts(&mut fx) {
            return Err(fx.toast.unwrap_or_else(|| self.state.workspace_message(
                "无法保存此窗口的编辑。", "Could not save this window's edits.",
            )));
        }
        if let Some(reason) = self.state.window_reader_draft_notice() { return Err(reason); }
        if !self.state.flush_preferences(&mut fx) {
            let reason = fx.toast.unwrap_or_default();
            return Err(self.state.workspace_message(
                &format!("设置保存失败。{reason}"), &format!("Could not save settings. {reason}"),
            ));
        }
        if self.state.has_unsaved_library_changes() { self.state.retry_library_save()?; }
        for tab in self.state.view.workspace.all_tabs() {
            if let WorkspaceTab::Reader(id) = tab { self.state.save_tab_position_checked(&id)?; }
        }
        if self.windows.mounted == self.windows.focused {
            self.state.pdf_reading.pause_when_hidden(Instant::now());
        }
        Ok(())
    }

    /// 保存失败时在关闭确认里保留错误与重试机会。
    fn flush_workspace_session(&mut self, closing: Option<u64>) -> bool {
        let outcome = if closing.is_some() { self.persist_workspace_session_except(closing) }
            else { self.persist_workspace_session() };
        if let Err(error) = outcome {
            let notice = self.state.workspace_message(
                &format!("工作区布局保存失败。{error}\n请返回修复后重试。"),
                &format!("Could not save the workspace layout. {error}\nGo back, fix the problem, and try again."),
            );
            self.block_workspace_close(Some(notice));
            self.windows.session.save_failed_window = Some(self.windows.mounted);
            return false;
        }
        true
    }

    /// 标出失败窗口及恢复操作。
    fn window_close_error(&self, id: u64, error: &str) -> String {
        let number = id + 1;
        self.state.workspace_message(
            &format!("窗口 {number} · {error}\n请返回该窗口处理后，再次关闭。"),
            &format!("Window {number} · {error}\nReturn to this window, resolve the problem, and try closing again."),
        )
    }

    /// 记录具体阻塞原因供退出对话框显示。
    fn block_workspace_close(&mut self, notice: Option<String>) -> bool {
        if self.windows.session.save_failed_window == Some(self.windows.mounted) {
            self.windows.session.save_failed_window = None;
        }
        if let Some(message) = &notice { self.state.view.status_banner = Some(message.clone()); }
        self.state.view.close_notice = notice;
        self.state.view.close_confirm_open = true;
        false
    }

    /// 清理当前窗口的退出提示。
    pub(super) fn clear_workspace_close_notice(&mut self) {
        if self.windows.session.save_failed_window == Some(self.windows.mounted) {
            self.windows.session.save_failed_window = None;
        }
        let view = &mut self.state.view;
        if view.status_banner == view.close_notice { view.status_banner = None; }
        view.close_notice = None;
        view.close_confirm_open = false;
    }
}
