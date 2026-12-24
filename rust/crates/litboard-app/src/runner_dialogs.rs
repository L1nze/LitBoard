//! 原生文件与目录选择器的请求和回传。

use super::LitBoardApp;
use crate::live_word::WordFileDialog;
use crate::state::DispatchEffects;
use cpui::{FileDialog, FileDialogOutcome, Ui};
use litboard_platform::DialogRequest;
use litboard_ui::{IntegrationAction, ReaderAction, UiAction};
use litboard_ui::integration_state::{CslAction, CslTarget};

impl LitBoardApp {
    /// 根据界面动作效果发起对应原生文件对话框。
    pub(super) fn apply_dialog_effects(&mut self, ui: &mut Ui<'_>, mut fx: DispatchEffects) {
        if let Some(key) = fx.settings_file_dialog.take() {
            if key.starts_with("agent-summary-folder-") {
                ui.show_file_dialog(key, FileDialog::open_folder().title("选择总结保存目录"));
            } else {
                ui.show_file_dialog(format!("settings-pick-{key}"), settings_dialog(&key));
            }
        }
        if let Some(req) = fx.file_dialog.take() {
            let key = match req {
                DialogRequest::PickFolder => "import-folder",
                DialogRequest::SaveExport { .. } => "export-library",
                DialogRequest::OpenPapers => "import-files",
            };
            ui.show_file_dialog(key, build_file_dialog(req));
        }
        if let Some(dialog) = fx.word_file_dialog.take() { show_word_file_dialog(ui, dialog); }
        show_integration_dialogs(ui, &fx);
        self.show_attachment_dialogs(ui, fx);
    }

    /// 打开文献附件或阅读笔记导出对话框并记录目标。
    fn show_attachment_dialogs(&mut self, ui: &mut Ui<'_>, fx: DispatchEffects) {
        if let Some(pid) = fx.attach_files_for_paper {
            self.window_dialogs().attach_paper = Some(pid);
            ui.show_file_dialog("attach-paper-files", FileDialog::open_files().title("添加附件到文献"));
        }
        if let Some(tab_id) = fx.open_note_docx_tab_id {
            self.window_dialogs().note_docx_tab = Some(tab_id);
            ui.show_file_dialog(
                "note-export-docx",
                FileDialog::save_file().title("导出阅读笔记或批注")
                    .file_name("litboard-reading-notes.docx").filter("Word 文档", &["docx"])
                    .filter("Markdown 文档", &["md"]),
            );
        }
    }

    /// 轮询各类文件对话框回传并分发相应操作。
    pub(super) fn poll_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        self.poll_settings_dialogs(ui);
        self.poll_summary_folder_dialog(ui);
        if let Some(paths) = ui.file_dialog_result("agent-attach") {
            let action = UiAction::AttachAgentPaths(paths.iter().map(|p| p.to_string_lossy().into_owned()).collect());
            let fx = self.state.dispatch(action);
            self.apply_effects(ui, fx);
        }
        if let Some(outcome) = ui.file_dialog_outcome("export-main-pdfs") {
            let path = match outcome {
                FileDialogOutcome::Chosen(paths) if paths.len() == 1 => paths.first().cloned(),
                _ => None,
            };
            let fx = self.state.dispatch(UiAction::Integration(IntegrationAction::ExportPdfsTo(path)));
            self.state.integrations.pending_pdf_export.clear();
            self.apply_effects(ui, fx);
        }
        self.poll_integration_dialogs(ui);
        self.poll_word_file_dialogs(ui);
        self.poll_attachment_dialogs(ui);
        self.poll_import_dialogs(ui);
    }

    /// 将原生目录选择或取消回传给同一保存请求。
    fn poll_summary_folder_dialog(&mut self, ui: &mut Ui<'_>) {
        use crate::agent_runtime::agent_summary_save::summary_dialog_key;
        use litboard_ui::ai_state::{AgentAction, AgentSaveDestination};
        let Some(id) = self.state.summary_picker_id().map(str::to_owned) else { return };
        let Some(outcome) = ui.file_dialog_outcome(summary_dialog_key(&id)) else { return };
        let choice = match outcome {
            FileDialogOutcome::Chosen(paths) if paths.len() == 1 => AgentSaveDestination::Selected(paths[0].clone()),
            _ => AgentSaveDestination::Cancel,
        };
        let fx = self.state.dispatch(UiAction::Agent(AgentAction::SaveDestination(id, choice)));
        self.apply_effects(ui, fx);
    }

    /// 接收设置路径选择及Zotero报告导出回传。
    fn poll_settings_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result("settings-pick-zotero-report") {
            let fx = self.state.finish_zotero_report_export(paths.first().map(|p| p.as_path()));
            self.apply_effects(ui, fx);
        }
        for key in ["data", "agent", "zotero", "bib"] {
            if let Some(paths) = ui.file_dialog_result(format!("settings-pick-{key}"))
                && let Some(path) = paths.first()
            {
                let fx = self.state.apply_picked_settings_path(key, path);
                self.apply_effects(ui, fx);
            }
        }
    }

    /// 接收引文样式、图谱及文献导出路径并分发操作。
    fn poll_integration_dialogs(&mut self, ui: &mut Ui<'_>) {
        for (dlg_key, make_act) in [
            ("word-csl-file", IntegrationAction::SetCustomCslPath as fn(String) -> IntegrationAction),
            ("cite-csl-file", |path| IntegrationAction::Csl(CslTarget::Citation, CslAction::FilePicked(path))),
            ("graph-export-html", IntegrationAction::ExportGraphHtmlTo),
            ("export-word-docx", IntegrationAction::ExportWordDocxTo),
        ] {
            if let Some(paths) = ui.file_dialog_result(dlg_key)
                && let Some(first) = paths.first()
            {
                let action = UiAction::Integration(make_act(first.to_string_lossy().into_owned()));
                let fx = self.state.dispatch(action);
                self.apply_effects(ui, fx);
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("export-library") {
            let action = match (outcome, self.state.integrations.pending_export.as_ref()) {
                (FileDialogOutcome::Chosen(paths), Some(pending)) if paths.len() == 1 => {
                    IntegrationAction::ExportLibraryTo(pending.format, paths[0].clone())
                }
                _ => IntegrationAction::CancelLibraryExport,
            };
            let fx = self.state.dispatch(UiAction::Integration(action));
            self.state.integrations.pending_export = None;
            self.apply_effects(ui, fx);
        }
    }

    /// 回传 Word 文件选择及取消结果。
    fn poll_word_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        for (key, make_action) in [
            ("word-zotero-source", IntegrationAction::WordZoteroSourcePicked as fn(_) -> _),
            ("word-copy-target", IntegrationAction::WordCopyTargetPicked),
        ] {
            if let Some(outcome) = ui.file_dialog_outcome(key) {
                let path = match outcome {
                    FileDialogOutcome::Chosen(paths) => paths.first().cloned(),
                    _ => None,
                };
                let fx = self.state.dispatch(UiAction::Integration(make_action(path)));
                self.apply_effects(ui, fx);
            }
        }
    }

    /// 按保存框原标签回传路径或清除请求。
    fn poll_note_export(&mut self, ui: &mut Ui<'_>) {
        let Some(outcome) = ui.file_dialog_outcome("note-export-docx") else { return };
        let Some(tab_id) = self.window_dialogs().note_docx_tab.take() else { return };
        if let FileDialogOutcome::Chosen(paths) = outcome && let Some(path) = paths.first() {
            let action = UiAction::Reader(ReaderAction::ExportNoteDocxTo {
                tab_id: tab_id.clone(), path: path.to_string_lossy().into_owned(),
            });
            let fx = self.state.dispatch(action);
            self.apply_effects(ui, fx);
        }
        self.state.pending_pdf_export = None;
        if let Some(view) = self.state.view.reader_workbench.epub_views.get_mut(&tab_id) {
            view.pending_note_export = None;
        }
    }

    /// 接收附件路径及阅读笔记导出结果。
    fn poll_attachment_dialogs(&mut self, ui: &mut Ui<'_>) {
        self.poll_note_export(ui);
        if let Some(paths) = ui.file_dialog_result("attach-paper-files")
            && let Some(paper_id) = self.window_dialogs().attach_paper.take()
        {
            let action = UiAction::AttachFilesToPaper {
                paper_id, paths: paths.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            };
            let fx = self.state.dispatch(action);
            self.apply_effects(ui, fx);
        }
    }

    /// 接收文献文件或目录选择结果并启动导入。
    fn poll_import_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result("import-files") {
            let summary = self.state.import_local_files(paths);
            self.state.view.status_banner = Some(summary.clone());
            ui.toast(summary);
        }
        if let Some(outcome) = ui.file_dialog_outcome("import-folder") {
            let paths = match outcome { FileDialogOutcome::Chosen(paths) => paths, _ => &[] };
            if let Err(err) = self.state.complete_folder_import_dialog(paths.to_vec()) {
                self.state.view.status_banner = Some(err.clone());
                ui.toast(err);
            }
        }
    }
}

/// 为设置中的报告、同步文件或目录构建选择器。
fn settings_dialog(key: &str) -> FileDialog {
    if key == "zotero-report" {
        FileDialog::save_file().title("保存 Zotero 核对报告").file_name("zotero-import-report.json").filter("JSON", &["json"])
    } else if key == "bib" {
        FileDialog::save_file().title("选择自动同步 .bib 路径").file_name("litboard.bib")
    } else {
        FileDialog::open_folder().title("选择目录")
    }
}

/// 打开助手附件、引文样式及各类集成导出对话框。
fn show_integration_dialogs(ui: &mut Ui<'_>, fx: &DispatchEffects) {
    if fx.open_agent_attach_dialog {
        ui.show_file_dialog(
            "agent-attach",
            FileDialog::open_files().title("选择图片、TXT 或参考文档")
                .filter("参考文档与图片", &["png", "jpg", "jpeg", "webp", "gif", "txt", "md", "pdf", "epub", "docx", "xlsx", "pptx", "json", "csv"]),
        );
    }
    show_csl_picker(ui, fx);
    if fx.open_graph_export_dialog {
        ui.show_file_dialog(
            "graph-export-html", FileDialog::save_file().title("导出离线引文网络 HTML 快照")
                .file_name("litboard-citation-graph.html"),
        );
    }
    if fx.open_pdf_export_dialog {
        ui.show_file_dialog("export-main-pdfs", FileDialog::open_folder().title("选择导出 PDF 的文件夹"));
    }
    if fx.open_docx_export_dialog {
        ui.show_file_dialog(
            "export-word-docx", FileDialog::save_file().title("导出 Word（带可刷新引文域）")
                .file_name("litboard-citations.docx").filter("Word 文档", &["docx"]),
        );
    }
}

/// 使用稳定的选择框标识回传到发起入口。
fn show_csl_picker(ui: &mut Ui<'_>, fx: &DispatchEffects) {
    let key = match fx.csl_dialog_target {
        Some(CslTarget::Citation) => "cite-csl-file",
        Some(CslTarget::Word) => "word-csl-file",
        None if fx.open_csl_dialog => "word-csl-file",
        None => return,
    };
    ui.show_file_dialog(key, FileDialog::open_file().title("导入自定义 CSL 引文样式").filter("CSL 样式", &["csl"]));
}

/// 打开 Word 源文件或副本保存框。
fn show_word_file_dialog(ui: &mut Ui<'_>, request: WordFileDialog) {
    match request {
        WordFileDialog::ZoteroSource => ui.show_file_dialog(
            "word-zotero-source", FileDialog::open_file().title("选择要转换的 Zotero 引文文档").filter("Word 文档", &["docx"]),
        ),
        WordFileDialog::CopyTarget { directory, name, extension } => {
            let mut dialog = FileDialog::save_file().title("保存新的 Word 文档副本")
                .file_name(name).filter("Word 文档", &[extension.as_str()]);
            if let Some(directory) = directory { dialog = dialog.directory(directory); }
            ui.show_file_dialog("word-copy-target", dialog);
        }
    }
}

/// 按文献导入、目录选择或导出请求构建文件对话框。
fn build_file_dialog(request: DialogRequest) -> FileDialog {
    match request {
        DialogRequest::OpenPapers => FileDialog::open_files()
            .title("导入文献文件")
            .filter("文献格式", &["pdf", "epub", "bib", "bibtex", "txt", "ris", "json", "djvu", "mobi", "azw3", "doc", "docx", "odt", "rtf"]),
        DialogRequest::PickFolder => FileDialog::open_folder().title("选择要导入的文献文件夹"),
        DialogRequest::SaveExport { default_name } => FileDialog::save_file()
            .title("保存文献导出文件").file_name(default_name),
    }
}
