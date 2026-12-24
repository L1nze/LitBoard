//! 只导出勾选时的本地主 PDF。后台逐个复制，避免覆盖已有文件。

use crate::pdf_direct_import::{pdf_target, render_safe_pdf_stem};
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};

impl AppState {
    /// 冻结选择，跳过回收站及没有本地主件的条目。
    pub(crate) fn request_pdf_export(&mut self, fx: &mut DispatchEffects) {
        self.request_scoped_pdf_export(&litboard_ui::ExportTarget::Checked, fx);
    }

    /// 将指定范围的主件与文件名冻结到目录选择器。
    pub(crate) fn request_scoped_pdf_export(&mut self, target: &litboard_ui::ExportTarget, fx: &mut DispatchEffects) {
        if !self.integrations.pending_pdf_export.is_empty() {
            fx.toast = Some("请先完成当前 PDF 导出或取消选择".into());
            return;
        }
        let files: Vec<_> = self.export_papers(target).iter()
            .filter_map(|p| {
                let primary = p.attachments.iter().find(|a| a.kind == "pdf")?;
                let path = PathBuf::from(&primary.path);
                if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("pdf") { return None; }
                Some((path, render_safe_pdf_stem(p, "")))
            }).collect();
        fx.open_pdf_export_dialog = !files.is_empty();
        if files.is_empty() { fx.toast = Some("所选条目没有本地 PDF 附件".into()); }
        self.integrations.pending_pdf_export = files;
    }

    /// 只消费这次目录选择对应的文件清单。
    pub(crate) fn export_pdfs_to(&mut self, destination: Option<PathBuf>) {
        let files = std::mem::take(&mut self.integrations.pending_pdf_export);
        let Some(dir) = destination.filter(|_| !files.is_empty()) else { return };
        self.settings_rt.bg.spawn(move |cancel| {
            let (mut copied, mut failed) = (0, 0);
            for (source, stem) in files {
                if cancel.is_cancelled() { break; }
                match copy_primary(&source, &dir, &stem) {
                    Ok(()) => copied += 1,
                    Err(_) => failed += 1,
                }
            }
            let stopped = if cancel.is_cancelled() { "已停止，" } else { "" };
            BgJobResult::PdfExported(format!("{stopped}已导出 {copied} 个 PDF，失败 {failed} 个 · {}", dir.display()))
        });
    }
}

/// 文件头验证通过后独占新文件，重名自动编号。
fn copy_primary(source: &Path, dir: &Path, stem: &str) -> io::Result<()> {
    let mut input = File::open(source)?;
    let mut magic = [0u8; 5];
    input.read_exact(&mut magic)?;
    if &magic != b"%PDF-" { return Err(io::ErrorKind::InvalidData.into()); }
    input.rewind()?;
    for n in 1..=9999 {
        let target = pdf_target(dir, stem, n);
        let mut output = match File::create_new(&target) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
        if result.is_err() {
            drop(output);
            let _ = fs::remove_file(&target);
        }
        return result;
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
