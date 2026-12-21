//! `cpui::App` 实现与平台事件桥接（主题预设切换、文件导入对话框、剪贴板与退出守卫）。

use crate::state::{AppState, DispatchEffects};
use cpui::{App, AppControl, FileDialog, Options, TextScale, Ui, Waker, Window};
use litboard_platform::{
    ClipboardAction, CloseDecision, DialogRequest, SecondInstanceMessage, WindowConfig,
};
use litboard_ui::{litboard_dark_theme, litboard_light_theme, render_workspace, theme_for_preset};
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
    /// 后台线程在 `update` 中产生的待弹出提示。
    pending_toasts: Vec<String>,
    /// 待接收原生多选文件框回传的目标文献 ID。
    pending_attach_paper_id: Option<litboard_types::PaperId>,
}

impl LitBoardApp {
    /// 创建带指定合成文献数的应用实例。
    pub fn with_synthetic_count(count: usize) -> Self {
        let waker_slot: SharedWaker = Arc::new(Mutex::new(None));
        let mut state = AppState::with_synthetic_count(count);
        state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        state.set_settings_waker(Arc::clone(&waker_slot));
        Self { state, second_instance_rx: None, waker_slot: Some(waker_slot), pending_toasts: Vec::new(), pending_attach_paper_id: None }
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
        let waker_slot: SharedWaker = Arc::new(Mutex::new(None));
        let mut state = AppState::open_library_with_bootstrap(config_dir, library_dir, bootstrap_dir)?;
        state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        state.set_settings_waker(Arc::clone(&waker_slot));
        Ok(Self { state, second_instance_rx: None, waker_slot: Some(waker_slot), pending_toasts: Vec::new(), pending_attach_paper_id: None })
    }

    /// 绑定单实例监听通道与共享唤醒器以在 `update` 中唤醒并应用深链。
    pub fn with_second_instance_bridge(
        mut self,
        rx: Receiver<SecondInstanceMessage>,
        waker_slot: SharedWaker,
    ) -> Self {
        self.state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        self.state.set_settings_waker(Arc::clone(&waker_slot));
        self.second_instance_rx = Some(rx);
        self.waker_slot = Some(waker_slot);
        self
    }

    /// 按平台窗口配置构建 CPUI 启动选项（无系统标题栏，顶栏原生拖拽与自绘控制按钮）。
    pub fn window_options(config: &WindowConfig) -> Options {
        Options::new(config.title.clone())
            .app_id(config.app_id.clone())
            .size(config.width, config.height)
            .min_size(config.min_width, config.min_height)
            .centered()
            .decorations(false)
            .themes(litboard_light_theme(), litboard_dark_theme())
    }

    /// 将单次动作产生的副作用桥接到 CPUI 控件接口（保证主题预设与明暗外观始终一致）。
    fn apply_effects(&mut self, ui: &mut Ui<'_>, fx: DispatchEffects) {
        if let Some(preset) = fx.theme_preset {
            let app = if preset.is_dark() { cpui::Appearance::Dark } else { cpui::Appearance::Light };
            ui.set_appearance(app);
            ui.set_theme(theme_for_preset(preset));
        } else if let Some(app) = fx.appearance {
            ui.set_themes(litboard_light_theme(), litboard_dark_theme());
            ui.set_appearance(app.to_cpui());
        }
        if let Some(lang) = fx.language {
            ui.set_language(lang.tag());
        }
        if let Some(pct) = fx.font_scale_pct {
            ui.set_text_scale(TextScale::Fixed(f32::from(pct) / 100.0));
        }
        if let Some(key) = fx.settings_file_dialog {
            let dlg = if key == "bib" {
                FileDialog::save_file().title("选择自动同步 .bib 路径").file_name("litboard.bib")
            } else {
                FileDialog::open_folder().title("选择目录")
            };
            ui.show_file_dialog(format!("settings-pick-{key}"), dlg);
        }
        if let Some(ClipboardAction::CopyText(text)) = fx.clipboard {
            ui.copy_text(text);
        }
        if let Some(req) = fx.file_dialog {
            let key = match req {
                DialogRequest::PickFolder => "import-folder",
                _ => "import-files",
            };
            ui.show_file_dialog(key, build_file_dialog(req));
        }
        if fx.open_agent_attach_dialog {
            let dlg = FileDialog::open_files()
                .title("选择图片、TXT 或参考文档")
                .filter("多模态附件", &["png", "jpg", "jpeg", "webp", "txt", "md", "pdf", "json", "csv"]);
            ui.show_file_dialog("agent-attach", dlg);
        }
        if fx.open_csl_dialog {
            let dlg = FileDialog::open_file().title("导入自定义 CSL 引文样式").filter("CSL 样式", &["csl"]);
            ui.show_file_dialog("word-csl-file", dlg);
        }
        if fx.open_graph_export_dialog {
            let dlg = FileDialog::save_file()
                .title("导出离线引文网络 HTML 快照")
                .file_name("litboard-citation-graph.html");
            ui.show_file_dialog("graph-export-html", dlg);
        }
        if fx.open_docx_export_dialog {
            let dlg = FileDialog::save_file()
                .title("导出 Word（带可刷新引文）")
                .file_name("litboard-citations.docx")
                .filter("Word 文档", &["docx"]);
            ui.show_file_dialog("export-word-docx", dlg);
        }
        if let Some(pid) = fx.attach_files_for_paper {
            self.pending_attach_paper_id = Some(pid);
            let dlg = FileDialog::open_files().title("添加附件到文献");
            ui.show_file_dialog("attach-paper-files", dlg);
        }
        if let Some(msg) = fx.toast {
            ui.toast(msg);
        }
        if fx.should_quit {
            ui.quit();
        }
    }

    /// 接收原生文件或文件夹对话框回传并触发真实导入或设置路径更新。
    fn poll_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        for key in ["config", "library", "agent", "zotero", "backup", "bib"] {
            if let Some(paths) = ui.file_dialog_result(format!("settings-pick-{key}"))
                && let Some(path) = paths.first()
            {
                let fx = self.state.apply_picked_settings_path(key, path);
                self.apply_effects(ui, fx);
            }
        }
        if let Some(paths) = ui.file_dialog_result("agent-attach") {
            let str_paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let fx = self.state.dispatch(litboard_ui::UiAction::AttachAgentPaths(str_paths));
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("word-csl-file")
            && let Some(first) = paths.first()
        {
            let p = first.to_string_lossy().into_owned();
            let fx = self.state.dispatch(litboard_ui::UiAction::Integration(
                litboard_ui::IntegrationAction::SetCustomCslPath(p),
            ));
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("graph-export-html")
            && let Some(first) = paths.first()
        {
            let p = first.to_string_lossy().into_owned();
            let fx = self.state.dispatch(litboard_ui::UiAction::Integration(
                litboard_ui::IntegrationAction::ExportGraphHtmlTo(p),
            ));
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("export-word-docx")
            && let Some(first) = paths.first()
        {
            let p = first.to_string_lossy().into_owned();
            let fx = self.state.dispatch(litboard_ui::UiAction::Integration(
                litboard_ui::IntegrationAction::ExportWordDocxTo(p),
            ));
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("attach-paper-files")
            && let Some(paper_id) = self.pending_attach_paper_id.take()
        {
            let str_paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let fx = self.state.dispatch(litboard_ui::UiAction::AttachFilesToPaper { paper_id, paths: str_paths });
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("import-files") {
            let summary = self.state.import_local_files(paths);
            self.state.view.status_banner = Some(summary.clone());
            ui.toast(summary);
        }
        if let Some(paths) = ui.file_dialog_result("import-folder")
            && let Some(dir) = paths.first()
            && let Some(svc) = &mut self.state.library
        {
            let now = crate::actions_library::now_millis();
            let msg = match svc.import_folder_tree(dir, now) {
                Ok(stats) => {
                    let _ = svc.save_incremental();
                    format!("文件夹导入完成：新增 {} 篇", stats.added)
                }
                Err(e) => format!("文件夹导入失败：{e}"),
            };
            self.state.rebuild_projection();
            self.state.view.status_banner = Some(msg.clone());
            ui.toast(msg);
        }
    }
}

impl App for LitBoardApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(toast) = self.state.poll_agent_events() {
            ui.toast(toast);
        }
        self.pending_toasts.extend(self.state.poll_background_integrations());
        for msg in self.pending_toasts.drain(..) {
            ui.toast(msg);
        }
        self.poll_file_dialogs(ui);
        let bg_fx = self.state.poll_background_jobs();
        self.apply_effects(ui, bg_fx);
        self.state.maybe_trigger_auto_sync();
        self.state.run_periodic_housekeeping();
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
        if self.state.settings_rt.bg.in_flight > 0 && !self.state.housekeeping.force_quit_confirmed {
            self.state.view.close_confirm_open = true;
            return false;
        }
        match self.state.lifecycle.on_close_requested() {
            CloseDecision::AllowClose => true,
            CloseDecision::ConfirmDiscard => {
                self.state.view.close_confirm_open = true;
                false
            }
        }
    }

    fn update(&mut self, control: &mut AppControl<'_>) {
        self.state.set_shared_waker(control.waker());
        if let Some(slot) = &self.waker_slot && let Ok(mut guard) = slot.lock() && guard.is_none() {
            *guard = Some(control.waker());
        }
        let _ = self.state.poll_agent_events();
        self.pending_toasts.extend(self.state.poll_background_integrations());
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
            .title("导入文献文件")
            .filter("文献格式", &["pdf", "epub", "bib", "bibtex", "ris", "json"]),
        DialogRequest::PickFolder => FileDialog::open_folder().title("选择要导入的文献文件夹"),
        DialogRequest::SaveExport { default_name } => FileDialog::save_file()
            .title("导出文献库")
            .file_name(default_name),
    }
}
