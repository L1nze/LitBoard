//! `cpui::App` 实现与平台事件桥接（窗口关闭保护、次实例深链、对话框与剪贴板）。

use crate::state::{AppState, DispatchEffects};
use cpui::{App, AppControl, FileDialog, Options, Ui, Waker, Window};
use litboard_platform::{
    ClipboardAction, CloseDecision, DialogRequest, SecondInstanceMessage, WindowConfig,
};
use litboard_ui::{litboard_dark_theme, litboard_light_theme, render_workspace};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

/// 跨线程共享的 CPUI 唤醒槽，供次实例后台监听唤醒空闲主窗口。
pub type SharedWaker = Arc<Mutex<Option<Waker>>>;

/// LitBoard CPUI 主应用壳。
pub struct LitBoardApp {
    /// 核心组合状态。
    pub state: AppState,
    /// 可选次实例深链消息接收端。
    second_instance_rx: Option<Receiver<SecondInstanceMessage>>,
    /// 共享唤醒器句柄。
    waker_slot: Option<SharedWaker>,
}

impl LitBoardApp {
    /// 创建带指定合成文献数的应用实例。
    pub fn with_synthetic_count(count: usize) -> Self {
        Self { state: AppState::with_synthetic_count(count), second_instance_rx: None, waker_slot: None }
    }

    /// 以真实本地配置与 SQLite 目录创建应用实例。
    pub fn open_library(config_dir: &std::path::Path, library_dir: &std::path::Path) -> Result<Self, String> {
        Ok(Self {
            state: AppState::open_library(config_dir, library_dir)?,
            second_instance_rx: None,
            waker_slot: None,
        })
    }

    /// 绑定单实例监听通道与共享唤醒器以在 `update` 中唤醒并应用深链。
    pub fn with_second_instance_bridge(
        mut self,
        rx: Receiver<SecondInstanceMessage>,
        waker_slot: SharedWaker,
    ) -> Self {
        self.second_instance_rx = Some(rx);
        self.waker_slot = Some(waker_slot);
        self
    }

    /// 按平台窗口配置构建 CPUI 启动选项。
    pub fn window_options(config: &WindowConfig) -> Options {
        Options::new(config.title.clone())
            .app_id(config.app_id.clone())
            .size(config.width, config.height)
            .min_size(config.min_width, config.min_height)
            .centered()
            .themes(litboard_light_theme(), litboard_dark_theme())
    }

    /// 将单次动作产生的副作用桥接到 CPUI 控件接口。
    fn apply_effects(&mut self, ui: &mut Ui<'_>, fx: DispatchEffects) {
        if let Some(app) = fx.appearance {
            ui.set_appearance(app.to_cpui());
        }
        if let Some(lang) = fx.language {
            ui.set_language(lang.tag());
        }
        if let Some(ClipboardAction::CopyText(text)) = fx.clipboard {
            ui.copy_text(text);
        }
        if let Some(req) = fx.file_dialog {
            ui.show_file_dialog("import-files", build_file_dialog(req));
        }
        if let Some(msg) = fx.toast {
            ui.toast(msg);
        }
        if fx.should_quit {
            ui.quit();
        }
    }

    /// 接收原生文件对话框回传并更新顶部状态条。
    fn poll_file_dialog(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result("import-files") {
            let summary = format!("Selected {} file(s) for import", paths.len());
            self.state.view.status_banner = Some(summary.clone());
            ui.toast(summary);
        }
    }
}

impl App for LitBoardApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.poll_file_dialog(ui);
        let prev_sort = self.state.view.table_sort;
        let actions = render_workspace(ui, &mut self.state.view);
        if self.state.view.table_sort != prev_sort {
            self.state.rebuild_projection();
        }
        for action in actions {
            let fx = self.state.dispatch(action);
            self.apply_effects(ui, fx);
        }
    }

    fn close_requested(&mut self, _window: Window) -> bool {
        match self.state.lifecycle.on_close_requested() {
            CloseDecision::AllowClose => true,
            CloseDecision::ConfirmDiscard => {
                self.state.view.close_confirm_open = true;
                false
            }
        }
    }

    fn update(&mut self, control: &mut AppControl<'_>) {
        if let Some(slot) = &self.waker_slot && let Ok(mut guard) = slot.lock() && guard.is_none() {
            *guard = Some(control.waker());
        }
        let mut received = Vec::new();
        if let Some(rx) = &self.second_instance_rx {
            while let Ok(msg) = rx.try_recv() {
                received.push(msg);
            }
        }
        if !received.is_empty() {
            for msg in received {
                for target in msg.deep_links {
                    self.state.apply_deep_link(&target);
                }
            }
            if let Some(&win) = control.windows().first() {
                control.show_window(win);
                control.focus_window(win);
            }
        }
        if control.windows().is_empty() {
            control.quit();
        }
    }
}

/// 将平台层对话框请求转换为 CPUI `FileDialog`。
fn build_file_dialog(request: DialogRequest) -> FileDialog {
    match request {
        DialogRequest::OpenPapers => FileDialog::open_files()
            .title("Import Literature Files")
            .filter("Documents", &["pdf", "epub", "bib", "ris", "json"]),
        DialogRequest::PickFolder => FileDialog::open_folder().title("Select Library Folder"),
        DialogRequest::SaveExport { default_name } => FileDialog::save_file()
            .title("Export Library")
            .file_name(default_name),
    }
}
