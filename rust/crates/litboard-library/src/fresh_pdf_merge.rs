//! 本次新导入 PDF 联网命中已有 DOI 时的受保护自动归并。

use super::*;
use litboard_model::{normalize_hex64, normalize_paper};

impl WorkspaceService {
    /// 归并未编辑的本会话新 PDF，保留目标、附件及无关历史。
    pub fn merge_fresh_pdf(&mut self, imported: &PaperSnapshot, mut merged: PaperSnapshot) -> Result<(), DbError> {
        if self.has_unsaved_changes() {
            return Err(DbError::Io("存在未保存的更改，无法自动归并 PDF".into()));
        }
        if !self.is_fresh_pdf_source(imported) || !self.workspace.papers.contains(imported) {
            return Err(DbError::Io("新导入文献已变化或不属于本次导入".into()));
        }
        let target = self.workspace.papers.iter().find(|p| p.id == merged.id)
            .cloned().ok_or_else(|| DbError::Io("自动归并的目标题录不存在".into()))?;
        verify_source_file(imported)?;
        normalize_paper(&mut merged);
        let base = self.base_signatures.clone();
        let signatures = self.db_mut()?.merge_fresh_pdf(imported, &target, &merged, &base)?;
        self.workspace.papers.retain(|p| p.id != imported.id);
        if let Some(slot) = self.workspace.papers.iter_mut().find(|p| p.id == merged.id) {
            *slot = merged;
        }
        self.base_signatures = signatures;
        self.changes.capture_fresh_pdf_merge(imported.id.as_str(), target.id.as_str());
        self.finish_fresh_pdf_history(imported.id.as_str(), target.id.as_str());
        Ok(())
    }
}

/// 核验新导入PDF的单附件身份、本地路径及文件指纹。
fn verify_source_file(imported: &PaperSnapshot) -> Result<(), DbError> {
    let [att] = imported.attachments.as_slice() else {
        return Err(DbError::Io("新导入文献必须只有一个 PDF 附件".into()));
    };
    let path = Path::new(&att.path);
    let fingerprint = normalize_hex64(&att.fingerprint);
    if att.kind != "pdf" || fingerprint.is_empty() || !path.is_absolute() || !path.is_file() {
        return Err(DbError::Io("新导入 PDF 路径或指纹无效".into()));
    }
    if !litboard_assets::sha256_file(path).is_ok_and(|(hash, _)| hash == fingerprint) {
        return Err(DbError::Io("新导入 PDF 的文件内容已变化或不可读取".into()));
    }
    Ok(())
}
