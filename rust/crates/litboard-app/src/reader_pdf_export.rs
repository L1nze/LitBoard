//! 阅读器 Word 保存框与附件汇总的目标校验。

use super::{AppState, DispatchEffects, NoteSnapshot, PaperId, PaperSnapshot, Path, docx, write_docx};
use crate::reader_services::attachment_annotations;
use crate::reader_workbench_ops::belongs_to_reader;
use litboard_ui::ReaderTabView;

/// 保存框打开时确定的文献、附件及笔记身份。
pub(crate) struct PdfExport {
    tab_id: String,
    paper_id: PaperId,
    attachment_id: String,
    note: Option<(String, String)>,
}

impl AppState {
    /// 按当前附件范围提取批注和文献元数据。
    pub(super) fn scoped_paper(&self, tab: &ReaderTabView) -> Option<PaperSnapshot> {
        let mut paper = self.find_paper_clone(&tab.paper_id).filter(|p| p.deleted_at.is_none())?;
        if !paper.attachments.is_empty() && !paper.attachments.iter().any(|a| a.id.as_str() == tab.attachment_id) {
            return None;
        }
        paper.pdf_annotations = attachment_annotations(&paper, &tab.attachment_id).cloned().collect();
        paper.notes.clear();
        Some(paper)
    }

    /// 记录保存框目标，防止切换笔记后重定向。
    pub(crate) fn request_reader_pdf_word(&mut self, tab_id: &str, marks: bool, fx: &mut DispatchEffects) {
        match self.pdf_export_target(tab_id, marks) {
            Ok(target) => {
                self.pending_pdf_export = Some(target);
                fx.open_note_docx_tab_id = Some(tab_id.into());
            }
            Err(err) => fx.toast = Some(err),
        }
    }

    /// 验证导出范围并冻结身份。
    fn pdf_export_target(&self, tab_id: &str, marks: bool) -> Result<PdfExport, String> {
        let tab = self.view.reader_tabs.iter().find(|t| t.id == tab_id && t.kind == "PDF")
            .ok_or_else(|| "找不到 PDF 阅读标签".to_owned())?;
        let active = self.view.active_tab_id.as_deref() == Some(tab_id);
        if !active && !marks { return Err("请先切换到要导出的阅读标签".into()); }
        let note = if marks { None } else { self.reader_note_target(&tab.paper_id, None)? };
        if note.is_none() && self.scoped_paper(tab).is_none_or(|p| p.pdf_annotations.is_empty()) {
            return Err("请先选择笔记或添加批注".into());
        }
        Ok(PdfExport {
            tab_id: tab.id.clone(), paper_id: tab.paper_id.clone(), attachment_id: tab.attachment_id.clone(),
            note: note.map(|n| (n.id, n.paper_id)),
        })
    }

    /// 仅导出冻结目标，直接调用时读取当前选择。
    pub(super) fn export_pdf_word(&mut self, tab_id: &str, path: &Path) -> Result<(), String> {
        let target = match self.pending_pdf_export.take() {
            Some(target) if target.tab_id == tab_id => target,
            Some(target) => {
                self.pending_pdf_export = Some(target);
                return Err("保存框与阅读标签不匹配".into());
            }
            None => self.pdf_export_target(tab_id, false)?,
        };
        let tab = self.view.reader_tabs.iter().find(|t| t.id == target.tab_id && t.paper_id == target.paper_id
            && t.attachment_id == target.attachment_id && t.kind == "PDF").ok_or("原阅读标签已关闭或附件已变更")?;
        let mut paper = self.scoped_paper(tab).ok_or("原文献或附件已移除")?;
        if let Some((id, owner)) = target.note {
            return self.export_selected_note(&mut paper, &id, Some(&owner), path);
        }
        if paper.pdf_annotations.is_empty() { return Err("当前附件暂无批注".into()); }
        self.write_reader_word(&paper, &[], path)
    }

    /// 使用原笔记及引用库生成文档。
    pub(super) fn export_selected_note(&self, paper: &mut PaperSnapshot, id: &str, owner: Option<&str>, path: &Path) -> Result<(), String> {
        let note = self.workspace_ref().notes.iter().find(|n| n.id == id && belongs_to_reader(n, &paper.id)
            && owner.is_none_or(|owner| n.paper_id == owner)).ok_or("原笔记已删除或归属已变更")?;
        paper.notes.clear();
        paper.pdf_annotations.clear();
        self.write_reader_word(paper, &[note], path)
    }

    /// 复用现有引文渲染与图片封包。
    fn write_reader_word(&self, paper: &PaperSnapshot, notes: &[&NoteSnapshot], path: &Path) -> Result<(), String> {
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
            let content = if let Some(note) = notes.first() { self.editor_text(note) }
                else { super::format_annotations_markdown(paper) };
            return crate::cred_vault::atomic_write_bytes(path, content.as_bytes());
        }
        let sources: Vec<_> = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).collect();
        let style = self.export_csl_style()?;
        let bytes = docx::build(paper, notes, &sources, &style, Some(&self.settings_rt.config_dir))?;
        write_docx(path, &bytes)
    }
}
