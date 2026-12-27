//! `cpui::App` 实现与平台事件桥接。

#[path = "runner_dialogs.rs"]
mod dialogs;
#[path = "runner_startup.rs"]
mod startup;
#[path = "runner_instance.rs"]
mod instance;
pub use instance::DesktopInstance;
#[path = "runner_appearance.rs"]
mod appearance;
#[path = "runner_windows.rs"]
mod windows;
use appearance::apply_appearance;
#[cfg(test)]
#[path = "runner_source_tests.rs"]
mod source_tests;
#[cfg(test)]
#[path = "runner_instance_tests.rs"]
mod instance_tests;

use crate::state::{AppState, DispatchEffects};
use cpui::{App, AppControl, TextScale, Ui, Waker, Window};
use litboard_platform::{ClipboardAction, SecondInstanceMessage, WindowConfig, parse_litboard_url};
use litboard_ui::render_workspace;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// 跨线程共享的 CPUI 唤醒槽，供次实例后台监听唤醒空闲主窗口。
pub type SharedWaker = Arc<Mutex<Option<Waker>>>;

/// LitBoard CPUI 主应用壳。
pub struct LitBoardApp {
    /// 核心组合状态。
    pub state: AppState,
    /// 原生窗口和各自的工作区视图。
    windows: windows::DesktopWindows,
    /// 共享唤醒器句柄。
    waker_slot: Option<SharedWaker>,
    /// 后台线程在 `update` 中产生的待弹出提示。
    theme_initialized: bool,
    pending_toasts: Vec<String>,
}

impl LitBoardApp {
    /// 创建带指定合成文献数的应用实例。
    pub fn with_synthetic_count(count: usize) -> Self {
        Self::new(AppState::with_synthetic_count(count))
    }

    /// 打开命令行演示库并保留临时目录错误。
    pub fn open_demo() -> Result<Self, String> {
        let mut state = AppState::open_synthetic(36)?;
        state.view.demo_mode = true;
        Ok(Self::new(state))
    }

    /// 以真实本地配置与 SQLite 目录创建应用实例。
    pub fn open_library(config_dir: &std::path::Path, library_dir: &std::path::Path) -> Result<Self, String> {
        Self::open_library_with_bootstrap(config_dir, library_dir, None)
    }

    /// 以真实配置、库目录及可选引导目录创建应用实例。
    pub fn open_library_with_bootstrap(
        config_dir: &std::path::Path,
        library_dir: &std::path::Path,
        bootstrap_dir: Option<&std::path::Path>,
    ) -> Result<Self, String> {
        let state = AppState::open_library_with_bootstrap(config_dir, library_dir, bootstrap_dir)?;
        Ok(Self::new(state))
    }

    /// 初始化应用外壳并为后台任务绑定共享唤醒器。
    fn new(mut state: AppState) -> Self {
        let waker_slot: SharedWaker = Arc::new(Mutex::new(None));
        state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        state.set_settings_waker(Arc::clone(&waker_slot));
        state.set_zotero_cloud_waker(Arc::clone(&waker_slot));
        Self {
            theme_initialized: false,
            state,
            windows: Default::default(),
            waker_slot: Some(waker_slot),
            pending_toasts: Vec::new(),
        }
    }

    /// 绑定单实例监听通道与共享唤醒器以在 `update` 中应用深链。
    pub fn with_second_instance_bridge(
        self, rx: Receiver<SecondInstanceMessage>, waker_slot: SharedWaker,
    ) -> Self {
        self.with_desktop_instance(DesktopInstance::external(rx, waker_slot))
    }

    /// 让实例守卫随桌面库切换和释放。
    pub fn with_desktop_instance(mut self, instance: DesktopInstance) -> Self {
        let waker_slot = instance.waker.clone();
        self.state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        self.state.set_settings_waker(Arc::clone(&waker_slot));
        self.state.set_zotero_cloud_waker(Arc::clone(&waker_slot));
        self.state.housekeeping.instance = Some(instance);
        self.waker_slot = Some(waker_slot);
        self
    }

    /// 派发程序启动参数中的出处链接。
    pub fn apply_startup_links(&mut self, args: &[String]) {
        for target in args.iter().skip(1).filter_map(|arg| parse_litboard_url(arg)) {
            self.apply_workspace_startup_link(&target);
        }
    }

    /// 桥接单次动作产生的界面副作用。
    fn apply_effects(&mut self, ui: &mut Ui<'_>, mut fx: DispatchEffects) {
        apply_appearance(ui, &fx, self.state.settings.reduce_motion);
        if let Some(lang) = fx.language {
            ui.set_language(lang.tag());
        }
        if let Some(pct) = fx.font_scale_pct {
            ui.set_text_scale(TextScale::Fixed(litboard_ui::settings_state::effective_text_scale(pct)));
        }
        if let Some(ClipboardAction::CopyText(text)) = fx.clipboard.take() {
            ui.copy_text(text);
        }
        let (toast, quit) = (fx.toast.take(), fx.should_quit);
        self.apply_dialog_effects(ui, fx);
        if let Some(msg) = toast {
            ui.toast(msg);
        }
        if quit {
            ui.quit();
        }
    }

    /// 汇集后台消息，切换标签后仍继续阅读任务。
    fn poll_events(&mut self) {
        self.pending_toasts.extend(self.state.poll_reader_jobs());
        self.pending_toasts.extend(self.state.poll_agent_events());
        self.pending_toasts.extend(self.state.poll_background_integrations());
        self.pending_toasts.extend(self.state.poll_zotero_cloud_job());
    }

    /// 接收后台与文件结果并维护库。
    fn poll_frame_jobs(&mut self, ui: &mut Ui<'_>) -> bool {
        self.poll_file_dialogs(ui);
        if self.focused_workspace_window() != Some(ui.window()) { return true; }
        self.poll_events();
        if self.state.epub_tts.is_playing() && !self.state.epub_tts.is_paused() {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }
        for msg in self.pending_toasts.drain(..) {
            ui.toast(msg);
        }
        let bg_fx = self.state.poll_background_jobs();
        let quit = bg_fx.should_quit;
        self.apply_effects(ui, bg_fx);
        if quit { return false; }
        self.state.run_periodic_housekeeping();
        true
    }

    /// 退出确认后停止本帧后续任务。
    fn render_actions(&mut self, ui: &mut Ui<'_>) -> bool {
        self.refresh_window_projection();
        self.state.refresh_note_editors();
        let was_editing = self.state.view.detail_editing;
        let prev_sort = self.state.view.table_sort;
        let actions = render_workspace(ui, &mut self.state.view);
        if was_editing && !self.state.view.detail_editing && actions.is_empty() {
            self.state.view.reader_workbench.edit_notes_base = None;
            self.state.view.reader_workbench.edit_notes_failed = false;
        }
        if self.state.view.table_sort != prev_sort {
            self.state.rebuild_focused_library();
        }
        for action in actions {
            let mut fx = self.dispatch_window_action(ui, action);
            if fx.should_quit {
                self.finish_pdf_session();
                self.state.cancel_folder_import(&mut fx);
                self.apply_effects(ui, fx);
                return false;
            }
            self.apply_effects(ui, fx);
        }
        let mut fx = DispatchEffects::default();
        if !self.state.save_layout(&mut fx) { self.apply_effects(ui, fx); }
        self.poll_note_autosave(ui);
        true
    }

    /// 输入停止后防抖提交笔记，并请求下一帧。
    fn poll_note_autosave(&mut self, ui: &mut Ui<'_>) {
        if self.state.view.reload_confirm_open { return; }
        self.poll_paper_form_autosave(ui);
        let Some(at) = self.state.view.reader_workbench.note_input_at else { return };
        let delay = std::time::Duration::from_millis(500).saturating_sub(at.elapsed());
        if !delay.is_zero() { ui.request_repaint_after(delay); return; }
        let mut fx = DispatchEffects::default();
        self.state.flush_note_drafts(false, &mut fx);
        self.apply_effects(ui, fx);
        ui.request_repaint_after(std::time::Duration::from_millis(1));
    }

    /// 文献表单停输入后提交，保持编辑器焦点。
    fn poll_paper_form_autosave(&mut self, ui: &mut Ui<'_>) {
        let Some(at) = self.state.view.paper_edit_input_at else { return };
        let delay = std::time::Duration::from_millis(500).saturating_sub(at.elapsed());
        if !delay.is_zero() { ui.request_repaint_after(delay); return; }
        self.state.view.paper_edit_input_at = None;
        let mut fx = DispatchEffects::default();
        if self.state.flush_existing_note_drafts(false, &mut fx) {
            self.state.flush_paper_form(&mut fx);
        }
        self.apply_effects(ui, fx);
        ui.request_repaint_after(std::time::Duration::from_millis(1));
    }

    /// 关闭时提交已改变的PDF位置并暂停计时。
    fn finish_pdf_session(&mut self) {
        self.state.pdf_reading.pause_when_hidden(Instant::now());
        if let Some(tab_id) = self.state.active_pdf_tab().map(str::to_owned) {
            self.state.save_pdf_scroll(&tab_id);
        }
    }

    /// 逐帧推进目录导入并安排界面重绘及提示。
    fn poll_folder_import_frame(&mut self, ui: &mut Ui<'_>) {
        if self.state.view.integrations.folder_import_running {
            if let Some(message) = self.state.poll_folder_import() {
                ui.toast(message);
            }
            ui.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// 接收深链并激活已有主窗口。
    fn poll_second_instance(&mut self, control: &mut AppControl<'_>) {
        if self.apply_second_instance_links() && let Some(win) = self.focused_workspace_window() {
            control.show_window(win);
            control.focus_window(win);
        }
    }

}

impl App for LitBoardApp {
    /// 帧内应用外观及后台结果。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.show_workspace_session_windows(ui);
        if !self.prepare_workspace_frame(ui) { return; }
        if !self.theme_initialized {
            self.theme_initialized = true;
            self.apply_effects(ui, self.state.startup_effects());
        }
        if !self.poll_frame_jobs(ui) { return; }
        let was_editing = self.state.view.settings_open;
        if !self.render_actions(ui) { return; }
        if was_editing && !self.state.view.settings_open {
            self.state.sync_session_root();
        }
        self.poll_focused_window_jobs(ui);
    }

    /// 后台任务或未保存更改需要退出确认。
    fn close_requested(&mut self, window: Window) -> bool {
        let Some(id) = self.workspace_window_id(window) else { return true };
        self.mount_workspace_window(id);
        if self.is_last_workspace_window() {
            self.close_last_workspace()
        } else { self.close_workspace_only() }
    }

    /// 汇集后台事件和单实例唤醒。
    fn update(&mut self, control: &mut AppControl<'_>) {
        self.update_workspace_windows(control);
        self.state.set_shared_waker(control.waker());
        if let Some(slot) = &self.waker_slot && let Ok(mut guard) = slot.lock() && guard.is_none() {
            *guard = Some(control.waker());
        }
        self.poll_events();
        self.poll_second_instance(control);
        if control.windows().is_empty() {
            control.quit();
        }
    }
}
