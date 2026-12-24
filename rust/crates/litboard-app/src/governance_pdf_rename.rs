//! 单篇和选区 PDF 模板重命名的冻结目标与安全提交入口。

use crate::actions_library::now_millis;
use crate::pdf_direct_import::{pdf_target, rename_target, render_safe_pdf_stem};
use crate::state::{AppState, DispatchEffects};
use litboard_library::PdfPathMove;
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use litboard_ui::PdfRenameSource;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

impl AppState {
    /// 兼容以当前勾选立即执行的批量入口。
    pub(crate) fn handle_bulk_rename_pdfs(&mut self, template: &str, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        let sources = self.rename_sources(&ids, None);
        self.apply_pdf_renames(&sources, template, fx);
    }

    /// 确认前冻结主附件身份、路径及文件指纹。
    pub(crate) fn request_pdf_rename(&mut self, ids: &[PaperId], attachment: Option<&str>, fx: &mut DispatchEffects) {
        let sources = self.rename_sources(ids, attachment);
        if sources.is_empty() {
            fx.toast = Some("未找到可重命名的本地主 PDF，文件可能缺失或内容已变化".into());
            return;
        }
        self.view.gov.paper_pdf_template = self.settings.pdf_rename_template.clone();
        self.view.gov.paper_pdf_rename = sources;
    }

    /// 收集选区内能够核验内容的主 PDF。
    fn rename_sources(&self, ids: &[PaperId], attachment: Option<&str>) -> Vec<PdfRenameSource> {
        let ids: HashSet<_> = ids.iter().collect();
        self.workspace_ref().papers.iter().filter(|paper| ids.contains(&paper.id) && paper.deleted_at.is_none())
            .filter_map(|paper| rename_source(paper, attachment)).collect()
    }

    /// 单篇和批量共用一次文件及数据库事务。
    pub(crate) fn apply_pdf_renames(&mut self, sources: &[PdfRenameSource], template: &str, fx: &mut DispatchEffects) {
        let moves = match self.plan_pdf_renames(sources, template) {
            Ok(moves) if !moves.is_empty() => moves,
            Ok(_) => { fx.toast = Some("没有需要重命名的本地主 PDF".into()); return; }
            Err(error) => { fx.toast = Some(error); return; }
        };
        let Some(library) = &mut self.library else {
            fx.toast = Some("请在已打开的文献库中重命名 PDF".into());
            return;
        };
        let n = moves.len();
        let warning = match library.rename_pdf_paths(moves, now_millis()) {
            Ok(warning) => warning,
            Err(error) => {
                fx.toast = Some(self.report_library_error("重命名 PDF", error));
                return;
            }
        };
        let (undo, redo) = library.history_flags();
        self.sync_undo_flags(undo, redo);
        self.rebuild_projection();
        fx.toast = Some(warning.unwrap_or_else(|| format!("已重命名 {n} 篇文献的主 PDF")));
    }

    /// 构建不重名的改名计划并复核冻结的附件身份。
    fn plan_pdf_renames(&self, sources: &[PdfRenameSource], template: &str) -> Result<Vec<PdfPathMove>, String> {
        let mut reserved = HashSet::new();
        let mut moves = Vec::new();
        for source in sources {
            let paper = self.workspace_ref().papers.iter().find(|paper| paper.id == source.paper_id && paper.deleted_at.is_none())
                .filter(|paper| paper.attachments.iter().find(|att| att.kind == "pdf").is_some_and(|att| {
                    att.id.as_str() == source.attachment_id && att.path == source.path
                })).ok_or_else(|| "所选主 PDF 的附件或路径已变化".to_owned())?;
            let from = PathBuf::from(&source.path);
            let parent = from.parent().ok_or_else(|| "主 PDF 缺少原文件夹".to_owned())?;
            let stem = render_safe_pdf_stem(paper, template.trim());
            let to = choose_target(parent, &stem, &from, &reserved).ok_or_else(|| "无法生成无冲突的 PDF 文件名".to_owned())?;
            if from == to { continue; }
            reserved.insert(target_key(&to));
            moves.push(PdfPathMove {
                paper_id: source.paper_id.clone(), attachment_id: source.attachment_id.clone(),
                from, to, digest: source.digest.clone(),
            });
        }
        Ok(moves)
    }
}

/// 仅冻结真实文件且校验已有附件指纹。
fn rename_source(paper: &PaperSnapshot, expected: Option<&str>) -> Option<PdfRenameSource> {
    let att = paper.attachments.iter().find(|att| att.kind == "pdf")?;
    if expected.is_some_and(|id| id != att.id.as_str()) { return None; }
    let path = Path::new(&att.path);
    if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) { return None; }
    let (digest, _) = litboard_assets::sha256_file(path).ok()?;
    if !att.fingerprint.is_empty() && !att.fingerprint.eq_ignore_ascii_case(&digest) { return None; }
    Some(PdfRenameSource {
        paper_id: paper.id.clone(), attachment_id: att.id.to_string(), path: att.path.clone(),
        name: att.file_name.clone(), digest,
    })
}

/// 在磁盘和本次批量计划中都保留唯一名称。
fn choose_target(parent: &Path, stem: &str, from: &Path, reserved: &HashSet<PathBuf>) -> Option<PathBuf> {
    let first = rename_target(parent, stem, from)?;
    if !reserved.contains(&target_key(&first)) { return Some(first); }
    (2..=9999).map(|n| pdf_target(parent, stem, n)).find(|target| {
        !reserved.contains(&target_key(target)) && (target == from || std::fs::symlink_metadata(target)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound))
    })
}

/// 根据本机路径大小写规则记录计划内目标。
fn target_key(path: &Path) -> PathBuf {
    if cfg!(windows) { PathBuf::from(path.to_string_lossy().to_lowercase()) } else { path.to_path_buf() }
}
