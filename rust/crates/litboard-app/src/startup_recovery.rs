//! 启动时的损坏库确认，窗口关闭或取消时保留原件。

use cpui::{FileDialog, Ui};
use litboard_app::data_bootstrap::{StartupDataPaths, library_damaged, restore_selected};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

pub(crate) struct Prompt {
    library: PathBuf,
    source: PathBuf,
    error: String,
    reply: Sender<PathBuf>,
}

/// 在后台线程等候明确确认，失败后允许改选来源。
pub(super) fn confirm(paths: &StartupDataPaths, requests: Sender<Prompt>) -> Result<(), String> {
    let lib = &paths.library_dir;
    if !library_damaged(lib)? { return Ok(()); }
    let mut source = paths.legacy_backup_dir.clone().unwrap_or_else(|| lib.clone());
    let mut error = String::new();
    loop {
        let (reply, choice) = mpsc::channel();
        requests.send(Prompt { library: lib.clone(), source, error, reply })
            .map_err(|_| "已取消恢复".to_owned())?;
        source = choice.recv().map_err(|_| "已取消恢复".to_owned())?;
        match restore_selected(&paths.config_dir, lib, &source) {
            Ok(()) => return Ok(()),
            Err(reason) => error = reason,
        }
    }
}

/// 仅在用户确认后发送选择，取消文件框不触发恢复。
pub(super) fn show(ui: &mut Ui<'_>, current: &mut Option<Prompt>, requests: &Receiver<Prompt>) {
    if current.is_none() { *current = requests.try_recv().ok(); }
    let Some(prompt) = current.as_mut() else { return };
    if let Some(paths) = ui.file_dialog_result("recovery-source") && let Some(first) = paths.first() {
        prompt.source = first.clone();
        prompt.error.clear();
    }
    let mut confirm = false;
    ui.column().fill().gap(12).p(20).children(|ui| {
        ui.text("文献库损坏").font_semibold();
        ui.text(format!("待恢复的库  {}", prompt.library.display()));
        ui.text(format!("恢复来源  {}", prompt.source.display()));
        ui.text("目录将使用最新可用备份。恢复前会保留损坏的原库。");
        if !prompt.error.is_empty() { ui.text(&prompt.error); }
        ui.row().gap(8).children(|ui| {
            if ui.button("选择目录").clicked() { ui.show_file_dialog("recovery-source", FileDialog::open_folder()); }
            if ui.button("选择文件").clicked() { ui.show_file_dialog("recovery-source", FileDialog::open_file()); }
            confirm = ui.button("确认恢复").clicked();
            if ui.button("退出").clicked() { ui.request_close(); }
        });
    });
    if confirm && let Some(prompt) = current.take() {
        let _ = prompt.reply.send(prompt.source);
        ui.request_repaint_after(std::time::Duration::from_millis(16));
    }
}
