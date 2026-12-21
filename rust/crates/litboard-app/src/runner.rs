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
    theme_initialized: bool,
    pending_toasts: Vec<String>,
    /// 待接收原生多选文件框回传的目标文献 ID。
    pending_attach_paper_id: Option<litboard_types::PaperId>,
    /// 待导出阅读笔记 `.docx` 的阅读标签页 ID。
    pending_note_docx_tab: Option<String>,
}

impl LitBoardApp {
    /// 创建带指定合成文献数的应用实例。
    pub fn with_synthetic_count(count: usize) -> Self {
        let waker_slot: SharedWaker = Arc::new(Mutex::new(None));
        let mut state = AppState::with_synthetic_count(count);
        state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        state.set_settings_waker(Arc::clone(&waker_slot));
        state.set_zotero_cloud_waker(Arc::clone(&waker_slot));
        Self {
            theme_initialized: false,
            state, second_instance_rx: None, waker_slot: Some(waker_slot),
            pending_toasts: Vec::new(), pending_attach_paper_id: None, pending_note_docx_tab: None,
        }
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
        state.set_zotero_cloud_waker(Arc::clone(&waker_slot));
        Ok(Self {
            theme_initialized: false,
            state, second_instance_rx: None, waker_slot: Some(waker_slot),
            pending_toasts: Vec::new(), pending_attach_paper_id: None, pending_note_docx_tab: None,
        })
    }

    /// 绑定单实例监听通道与共享唤醒器以在 `update` 中唤醒并应用深链。
    pub fn with_second_instance_bridge(
        mut self,
        rx: Receiver<SecondInstanceMessage>,
        waker_slot: SharedWaker,
    ) -> Self {
        self.state.agent_bridge.set_waker(Arc::clone(&waker_slot));
        self.state.set_settings_waker(Arc::clone(&waker_slot));
        self.state.set_zotero_cloud_waker(Arc::clone(&waker_slot));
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

    /// 桥接单次动作产生的界面副作用。
    fn apply_effects(&mut self, ui: &mut Ui<'_>, mut fx: DispatchEffects) {
        if fx.appearance == Some(litboard_ui::UiAppearance::System) {
            ui.set_themes(litboard_light_theme(), litboard_dark_theme());
            ui.set_appearance(cpui::Appearance::System);
        } else if let Some(preset) = fx.theme_preset {
            ui.set_appearance(if preset.is_dark() { cpui::Appearance::Dark } else { cpui::Appearance::Light });
            ui.set_theme(theme_for_preset(preset));
        } else if let Some(app) = fx.appearance {
            ui.set_themes(litboard_light_theme(), litboard_dark_theme());
            ui.set_appearance(app.to_cpui());
        }
        if let Some(lang) = fx.language { ui.set_language(lang.tag()); }
        if let Some(pct) = fx.font_scale_pct { ui.set_text_scale(TextScale::Fixed(f32::from(pct) / 100.0)); }
        if let Some(ClipboardAction::CopyText(text)) = fx.clipboard.take() { ui.copy_text(text); }
        let (toast, quit) = (fx.toast.take(), fx.should_quit);
        self.apply_dialog_effects(ui, fx);
        if let Some(msg) = toast { ui.toast(msg); }
        if quit { ui.quit(); }
    }

    /// 弹出动作请求的各类原生文件与目录选择对话框。
    fn apply_dialog_effects(&mut self, ui: &mut Ui<'_>, fx: DispatchEffects) {
        if let Some(key) = fx.settings_file_dialog {
            let dlg = if key == "bib" { FileDialog::save_file().title("选择自动同步 .bib 路径").file_name("litboard.bib") } else { FileDialog::open_folder().title("选择目录") };
            ui.show_file_dialog(format!("settings-pick-{key}"), dlg);
        }
        if let Some(req) = fx.file_dialog {
            let key = match req {
                DialogRequest::PickFolder => "import-folder",
                DialogRequest::SaveExport { .. } => "export-library",
                DialogRequest::OpenPapers => "import-files",
            };
            ui.show_file_dialog(key, build_file_dialog(req));
        }
        if fx.open_agent_attach_dialog {
            ui.show_file_dialog("agent-attach", FileDialog::open_files().title("选择图片、TXT 或参考文档").filter("多模态附件", &["png", "jpg", "jpeg", "webp", "txt", "md", "pdf", "json", "csv"]));
        }
        if fx.open_csl_dialog { ui.show_file_dialog("word-csl-file", FileDialog::open_file().title("导入自定义 CSL 引文样式").filter("CSL 样式", &["csl"])); }
        if fx.open_graph_export_dialog { ui.show_file_dialog("graph-export-html", FileDialog::save_file().title("导出离线引文网络 HTML 快照").file_name("litboard-citation-graph.html")); }
        if fx.open_docx_export_dialog { ui.show_file_dialog("export-word-docx", FileDialog::save_file().title("导出 Word（带可刷新引文）").file_name("litboard-citations.docx").filter("Word 文档", &["docx"])); }
        if let Some(pid) = fx.attach_files_for_paper { self.pending_attach_paper_id = Some(pid); ui.show_file_dialog("attach-paper-files", FileDialog::open_files().title("添加附件到文献")); }
        if let Some(tab_id) = fx.open_note_docx_tab_id {
            self.pending_note_docx_tab = Some(tab_id);
            ui.show_file_dialog("note-export-docx", FileDialog::save_file().title("导出阅读笔记为 Word 文档").file_name("litboard-reading-notes.docx").filter("Word 文档", &["docx"]));
        }
    }

    /// 接收设置、导出与 AI 附件类文件对话框回传。
    fn poll_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        for key in ["config", "library", "agent", "zotero", "backup", "bib"] {
            if let Some(paths) = ui.file_dialog_result(format!("settings-pick-{key}")) && let Some(path) = paths.first() {
                let fx = self.state.apply_picked_settings_path(key, path);
                self.apply_effects(ui, fx);
            }
        }
        if let Some(paths) = ui.file_dialog_result("agent-attach") {
            let fx = self.state.dispatch(litboard_ui::UiAction::AttachAgentPaths(paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()));
            self.apply_effects(ui, fx);
        }
        for (dlg_key, make_act) in [
            ("word-csl-file", litboard_ui::IntegrationAction::SetCustomCslPath as fn(String) -> litboard_ui::IntegrationAction),
            ("graph-export-html", litboard_ui::IntegrationAction::ExportGraphHtmlTo),
            ("export-word-docx", litboard_ui::IntegrationAction::ExportWordDocxTo),
        ] {
            if let Some(paths) = ui.file_dialog_result(dlg_key) && let Some(first) = paths.first() {
                let fx = self.state.dispatch(litboard_ui::UiAction::Integration(make_act(first.to_string_lossy().into_owned())));
                self.apply_effects(ui, fx);
            }
        }
        if let Some(paths) = ui.file_dialog_result("export-library")
            && let Some(fmt) = self.state.integrations.pending_export.take() && let Some(path) = paths.first() {
            let action = litboard_ui::IntegrationAction::ExportLibraryTo(fmt, path.clone());
            let fx = self.state.dispatch(litboard_ui::UiAction::Integration(action));
            self.apply_effects(ui, fx);
        }
        self.poll_import_dialogs(ui);
    }

    /// 汇集后台消息，切换标签后仍继续阅读任务。
    fn poll_events(&mut self) {
        self.pending_toasts.extend(self.state.poll_reader_jobs());
        self.pending_toasts.extend(self.state.poll_agent_events());
        self.pending_toasts.extend(self.state.poll_background_integrations());
        self.pending_toasts.extend(self.state.poll_zotero_cloud_job());
    }

    /// 接收阅读笔记导出、单篇挂附件及批量导入类对话框回传。
    fn poll_import_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result("note-export-docx") && let Some(first) = paths.first()
            && let Some(tab_id) = self.pending_note_docx_tab.take().or_else(|| self.state.view.active_tab_id.clone())
        {
            let fx = self.state.dispatch(litboard_ui::UiAction::Reader(litboard_ui::ReaderAction::ExportNoteDocxTo { tab_id, path: first.to_string_lossy().into_owned() }));
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("attach-paper-files") && let Some(paper_id) = self.pending_attach_paper_id.take() {
            let fx = self.state.dispatch(litboard_ui::UiAction::AttachFilesToPaper { paper_id, paths: paths.iter().map(|p| p.to_string_lossy().into_owned()).collect() });
            self.apply_effects(ui, fx);
        }
        if let Some(paths) = ui.file_dialog_result("import-files") {
            let summary = self.state.import_local_files(paths);
            self.state.view.status_banner = Some(summary.clone());
            ui.toast(summary);
        }
        if let Some(paths) = ui.file_dialog_result("import-folder") && let Some(dir) = paths.first() && let Some(svc) = &mut self.state.library {
            let msg = match svc.import_folder_tree(dir, crate::actions_library::now_millis()) {
                Ok(stats) => match self.state.retry_library_save() {
                    Ok(()) => format!("文件夹导入完成：新增 {} 篇", stats.added),
                    Err(err) => err,
                },
                Err(e) => format!("文件夹导入失败：{e}"),
            };
            self.state.rebuild_projection();
            self.state.view.status_banner = Some(msg.clone());
            ui.toast(msg);
        }
    }
}

impl App for LitBoardApp {
    /// 帧内应用外观及后台结果。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if !self.theme_initialized {
            self.theme_initialized = true;
            if self.state.view.settings.theme_id == "auto" {
                ui.set_themes(litboard_light_theme(), litboard_dark_theme());
                ui.set_appearance(cpui::Appearance::System);
            }
        }
        self.poll_events();
        if self.state.epub_tts.is_playing() && !self.state.epub_tts.is_paused() {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }
        for msg in self.pending_toasts.drain(..) { ui.toast(msg); }
        self.poll_file_dialogs(ui);
        let bg_fx = self.state.poll_background_jobs();
        self.apply_effects(ui, bg_fx);
        self.state.maybe_trigger_auto_sync();
        self.state.run_periodic_housekeeping();
        let prev_sort = self.state.view.table_sort;
        let was_editing = self.state.view.settings_open;
        let actions = render_workspace(ui, &mut self.state.view);
        if self.state.view.table_sort != prev_sort { self.state.rebuild_projection(); }
        for action in actions {
            let fx = self.state.dispatch(action);
            self.apply_effects(ui, fx);
        }
        if was_editing && !self.state.view.settings_open { self.state.sync_session_root(); }
    }

    /// 后台任务或未保存更改需要退出确认。
    fn close_requested(&mut self, _window: Window) -> bool {
        let pending = self.state.settings_rt.bg.in_flight > 0 || self.state.has_unsaved_library_changes();
        if pending && !self.state.housekeeping.force_quit_confirmed {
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

    /// 汇集后台事件和单实例唤醒。
    fn update(&mut self, control: &mut AppControl<'_>) {
        self.state.set_shared_waker(control.waker());
        if let Some(slot) = &self.waker_slot && let Ok(mut guard) = slot.lock() && guard.is_none() {
            *guard = Some(control.waker());
        }
        self.poll_events();
        let mut received = Vec::new();
        if let Some(rx) = &self.second_instance_rx { received.extend(rx.try_iter()); }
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
