//! 解析导出范围，在选择路径前冻结文献数据和格式。

use crate::state::{AppState, DispatchEffects};
use litboard_model::PaperSnapshot;
use litboard_platform::DialogRequest;
use litboard_ui::{ExportFormat, ExportTarget};
use std::collections::BTreeSet;
use std::path::Path;

/// 仅保留文件选择器返回时所需的内容。
pub(crate) struct PendingExport {
    pub format: ExportFormat,
    text: String,
}

impl AppState {
    /// 直接调用的导出默认使用全库。
    pub(crate) fn dialog_export_target(&self) -> ExportTarget {
        if self.view.export_dialog_open { self.view.export_target.clone() } else { Default::default() }
    }

    /// 刷新所选范围的导出预览。
    pub(crate) fn refresh_export_preview(&mut self, fmt: ExportFormat) {
        self.view.export_format = fmt;
        let full = self.scoped_export_text(&self.dialog_export_target(), fmt).unwrap_or_default();
        self.view.export_preview = full.chars().take(1200).collect();
    }

    /// 执行多格式导出并复制到剪贴板。
    pub(crate) fn execute_export(&mut self, fmt: ExportFormat, fx: &mut DispatchEffects) {
        match self.scoped_export_text(&self.dialog_export_target(), fmt) {
            Ok(text) => self.copy_text_effect("library:export", text, fx),
            Err(e) => fx.toast = Some(e),
        }
    }

    /// 解析独立菜单范围，过滤回收站与已失效的目标。
    pub(crate) fn export_papers(&self, target: &ExportTarget) -> Vec<PaperSnapshot> {
        let ws = self.workspace_ref();
        let ids = match target {
            ExportTarget::Papers(ids) => ids.iter().cloned().collect::<BTreeSet<_>>(),
            ExportTarget::Visible => self.view.visible_papers.iter().map(|p| p.id.clone()).collect(),
            ExportTarget::Checked => self.view.gov.checked_ids.clone(),
            ExportTarget::Folder(id) => {
                if !ws.folders.iter().any(|f| &f.id == id && f.deleted_at.is_none()) { return Vec::new(); }
                let folders = crate::folder_ops::selected_folder_descendants(&ws.folders, &[id.clone()].into());
                ws.papers.iter().filter(|p| p.folder_ids.iter().any(|f| folders.contains(f)))
                    .map(|p| p.id.clone()).collect()
            }
            ExportTarget::Scope(scope) => ws.papers.iter().filter(|p| crate::projection::matches_scope(p, *scope))
                .map(|p| p.id.clone()).collect(),
            ExportTarget::Library => ws.papers.iter().map(|p| p.id.clone()).collect(),
        };
        ws.papers.iter().filter(|p| p.deleted_at.is_none() && ids.contains(&p.id)).cloned().collect()
    }

    /// 备份只允许完整工作区，普通导出只包含活跃文献。
    pub(crate) fn scoped_export_text(&self, target: &ExportTarget, format: ExportFormat) -> Result<String, String> {
        if *target == ExportTarget::Library {
            return Ok(crate::tools_bridge::export_library_text(self.workspace_ref(), format));
        }
        if format == ExportFormat::JsonBackup { return Err("JSON 备份仅支持全库".into()); }
        let papers = self.export_papers(target);
        if papers.is_empty() { return Err("当前范围暂无可导出文献".into()); }
        Ok(crate::tools_bridge::export_papers_text(&papers, format))
    }

    /// 同一选择器只允许一个未完成请求。
    pub(crate) fn request_scoped_export(&mut self, target: ExportTarget, format: Option<ExportFormat>, fx: &mut DispatchEffects) {
        let Some(format) = format else { return self.request_scoped_pdf_export(&target, fx) };
        if self.integrations.pending_export.is_some() {
            fx.toast = Some("请先完成当前导出或取消选择".into());
            return;
        }
        let text = match self.scoped_export_text(&target, format) {
            Ok(text) if !text.is_empty() => text,
            Ok(_) => { fx.toast = Some("当前范围暂无可导出文献".into()); return; }
            Err(e) => { fx.toast = Some(e); return; }
        };
        let base = if target == ExportTarget::Library { "litboard" } else { "litboard-selected" };
        let default_name = match format {
            ExportFormat::CslJson => format!("{base}.csl.json"),
            ExportFormat::JsonBackup => "litboard-backup.json".into(),
            _ => format!("{base}.{}", crate::export_file::extension(format)),
        };
        self.integrations.pending_export = Some(PendingExport { format, text });
        fx.file_dialog = Some(DialogRequest::SaveExport { default_name });
    }

    /// 保存框只消费匹配的冻结请求，禁止覆盖自动同步目标。
    pub(crate) fn export_library_to(&mut self, format: ExportFormat, path: &Path, fx: &mut DispatchEffects) {
        let Some(pending) = self.integrations.pending_export.take() else {
            fx.toast = Some("导出请求已结束，请重新选择".into());
            return;
        };
        if pending.format != format {
            fx.toast = Some("导出格式已变化，请重新选择".into());
            return;
        }
        if crate::export_file::conflicts(path, &self.settings.bib_export_path) {
            fx.toast = Some("目标用于自动同步 .bib，请选择其他文件".into());
            return;
        }
        fx.toast = Some(match crate::export_file::publish(path, format, pending.text.as_bytes(), || true) {
            Ok(_) => format!("已导出文献：{}", path.display()),
            Err(e) => format!("导出失败：{e}"),
        });
    }
}
