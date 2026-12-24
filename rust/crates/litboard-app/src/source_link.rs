//! 按已登记附件、批注和页码定位出处。

use crate::actions_tools::reader_tab_key;
use crate::reader_services::primary_attachment;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{AnnotationSnapshot, AttachmentSnapshot, PaperSnapshot};
use litboard_platform::DeepLinkTarget;
use litboard_reader_core::TextAnchor;
use litboard_ui::{ReaderTabView, reader_types::ReaderSourceFocus};
use std::path::Path;

/// 保留异步打开后使用的定位请求。
#[derive(Debug, Default)]
pub(crate) struct SourcePosition {
    page: Option<usize>,
    cfi: String,
    text_anchor: Option<TextAnchor>,
    deleted_annotation: bool,
    focus: Option<ReaderSourceFocus>,
}

impl AppState {
    /// 查找启动链接所指向的阅读标签。
    pub(crate) fn source_link_reader_tab(&self, target: &DeepLinkTarget) -> Option<String> {
        let DeepLinkTarget::Paper { paper_id, attachment_id, annotation_id, page, epubcfi } = target else { return None };
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == paper_id && p.deleted_at.is_none())?;
        let annotation = source_annotation(paper, attachment_id, annotation_id);
        let position = source_position(annotation, annotation_id, *page, epubcfi);
        let attachment = source_attachment(paper, attachment_id, annotation, &position).ok()?;
        if let Some(attachment) = attachment { return Some(reader_tab_key(paper_id, attachment.id.as_str())); }
        self.is_reader_sample(paper).then(|| reader_tab_key(paper_id, ""))
    }

    /// 在同一入口处理系统和应用内出处。
    pub(crate) fn open_source_link(&mut self, target: &DeepLinkTarget, fx: &mut DispatchEffects) {
        let DeepLinkTarget::Paper { paper_id, attachment_id, annotation_id, page, epubcfi } = target else { return };
        let Some(paper) = self.find_paper_clone(paper_id).filter(|p| p.deleted_at.is_none()) else {
            fx.toast = Some(format!("未找到目标文献：{}", paper_id.as_str()));
            return;
        };
        if !self.flush_note_drafts(true, fx) { return; }
        if self.view.visible_papers.iter().all(|row| &row.id != paper_id) {
            self.view.scope = litboard_ui::LibraryScope::All;
            self.clear_filters();
        }
        self.handle_select_paper(Some(paper_id.clone()));
        let result = self.open_source_attachment(&paper, attachment_id, annotation_id, *page, epubcfi, fx);
        if let Err(err) = result { fx.toast = Some(err); }
    }

    /// 解析归属后打开精确的阅读标签。
    fn open_source_attachment(
        &mut self, paper: &PaperSnapshot, attachment: &str, annotation: &str, page: u32, cfi: &str,
        fx: &mut DispatchEffects,
    ) -> Result<(), String> {
        let ann = source_annotation(paper, attachment, annotation);
        let position = source_position(ann, annotation, page, cfi);
        let att = source_attachment(paper, attachment, ann, &position)?;
        let existing = self.view.reader_tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let tab_id = if let Some(att) = att {
            if self.library.is_some() { validate_readable(att)?; }
            self.handle_open_attachment(&paper.id, att.id.as_str(), fx);
            reader_tab_key(&paper.id, att.id.as_str())
        } else if self.library.is_none() {
            self.open_paper_reader(&paper.id, fx);
            self.view.active_tab_id.clone().unwrap_or_default()
        } else {
            return self.open_linked_paper_details(paper, page == 0 && annotation.is_empty() && cfi.is_empty());
        };
        if position.has_target() && self.active_source_tab(&tab_id, paper).is_some() {
            self.queue_or_locate_source(&tab_id, position, !existing.contains(&tab_id), fx);
        }
        Ok(())
    }

    /// 在现有库标签中显示没有阅读附件的链接目标。
    fn open_linked_paper_details(&mut self, paper: &PaperSnapshot, details_only: bool) -> Result<(), String> {
        if !details_only { return Err("该文献暂无可定位的本地附件".into()); }
        self.return_to_library();
        self.handle_select_paper(Some(paper.id.clone()));
        self.view.detail_drawer_open = true;
        Ok(())
    }

    /// 验证当前标签确实属于目标文献。
    fn active_source_tab(&self, tab_id: &str, paper: &PaperSnapshot) -> Option<&ReaderTabView> {
        self.view.reader_tabs.iter().find(|tab| tab.id == tab_id && tab.paper_id == paper.id
            && self.view.active_tab_id.as_deref() == Some(tab_id))
    }

    /// 新标签尚未完成打开时保留定位。
    fn queue_or_locate_source(&mut self, tab_id: &str, pos: SourcePosition, new_tab: bool, fx: &mut DispatchEffects) {
        if !self.open_docs.contains_key(tab_id) && let Some(job) = self.pdf_jobs.get_mut(tab_id) {
            job.pending_source = Some(pos);
        } else {
            fx.toast = self.apply_source_position(tab_id, pos, new_tab);
        }
    }

    /// 关闭未能定位的新阅读标签。
    pub(crate) fn apply_source_position(&mut self, tab_id: &str, pos: SourcePosition, new_tab: bool) -> Option<String> {
        match self.locate_reader_source(tab_id, pos) {
            Ok(message) => message,
            Err(error) => {
                if new_tab { self.close_reader_tab(tab_id); }
                Some(error)
            }
        }
    }

    /// 以已验证页码或 CFI 更新阅读器。
    fn locate_reader_source(&mut self, tab_id: &str, pos: SourcePosition) -> Result<Option<String>, String> {
        let Some(doc) = self.open_docs.get(tab_id) else { return Ok(None) };
        if !pos.cfi.is_empty() || matches!(doc, LoadedReaderDoc::Epub(_)) && pos.text_anchor.is_some() {
            if !matches!(doc, LoadedReaderDoc::Epub(_)) { return Err("目标附件不是 EPUB".into()); }
            if !self.locate_epub_anchor(tab_id, 0, &pos.cfi, pos.text_anchor.as_ref(), true) {
                return Err("EPUB 出处位置无效或已变更".into());
            }
            self.persist_reader_position(tab_id);
            return Ok(Some(pos.message("已定位到 EPUB 原文")));
        }
        if let Some(page) = pos.page {
            if page > doc.page_count() { return Err(format!("目标页码超出范围：第 {page} 页")); }
            self.reader_jump_page(tab_id, page);
            let message = pos.message(&format!("已定位到第 {page} 页"));
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.source_focus = pos.focus;
                if tab.source_focus.as_ref().is_some_and(|focus| !focus.rects.is_empty()) {
                    tab.bitmap_mode = true;
                }
            }
            return Ok(Some(message));
        }
        Ok(pos.deleted_annotation.then(|| "来源批注已删除".into()))
    }
}

impl SourcePosition {
    /// 检查链接是否带定位信息。
    fn has_target(&self) -> bool {
        self.page.is_some() || !self.cfi.is_empty() || self.text_anchor.is_some() || self.deleted_annotation
    }

    /// 说明已删除批注的降级定位。
    fn message(&self, located: &str) -> String {
        if self.deleted_annotation { format!("来源批注已删除（{located}）") } else { located.into() }
    }
}

/// 旧版空归属批注仅属于主附件。
fn source_annotation<'a>(paper: &'a PaperSnapshot, attachment: &str, id: &str) -> Option<&'a AnnotationSnapshot> {
    if id.is_empty() { return None; }
    paper.pdf_annotations.iter().find(|ann| ann.id == id && (attachment.is_empty()
        || ann.attachment_id == attachment
        || (ann.attachment_id.is_empty() && primary_attachment(paper) == attachment)))
}

/// 来源批注优先，其次使用原链接位置。
fn source_position(ann: Option<&AnnotationSnapshot>, id: &str, page: u32, cfi: &str) -> SourcePosition {
    let ann_page = ann.and_then(|a| a.position.page_index)
        .and_then(|i| usize::try_from(i).ok()).and_then(|i| i.checked_add(1));
    SourcePosition {
        page: ann_page.or_else(|| (page > 0).then_some(page as usize)),
        cfi: ann.and_then(|a| a.position.cfi.as_deref()).filter(|s| !s.is_empty()).unwrap_or(cfi).into(),
        text_anchor: ann.and_then(|a| a.position.text_anchor.as_ref()).map(crate::epub_ops::navigation::text_anchor),
        deleted_annotation: !id.is_empty() && ann.is_none(),
        focus: ann.zip(ann_page).map(|(ann, page)| ReaderSourceFocus {
            annotation_id: ann.id.clone(), page_index: page - 1,
            rects: ann.position.rects.iter().copied().filter(|r| r.iter().all(|v| v.is_finite())).collect(),
        }),
    }
}

/// 精确附件缺失时拒绝回落到主附件。
fn source_attachment<'a>(
    paper: &'a PaperSnapshot, attachment: &str, ann: Option<&AnnotationSnapshot>, pos: &SourcePosition,
) -> Result<Option<&'a AttachmentSnapshot>, String> {
    let id = if attachment.is_empty() { ann.map_or("", |a| a.attachment_id.as_str()) } else { attachment };
    if !id.is_empty() {
        let found = paper.attachments.iter().find(|a| a.id.as_str() == id)
            .ok_or_else(|| "指定附件不存在或已移除".to_owned())?;
        if !pos.cfi.is_empty() && found.kind != "epub" { return Err("目标附件不是 EPUB".into()); }
        return Ok(Some(found));
    }
    let kind = if pos.cfi.is_empty() { "pdf" } else { "epub" };
    let preferred = paper.attachments.iter().find(|a| a.kind == kind);
    if pos.cfi.is_empty() { Ok(preferred.or_else(|| paper.attachments.iter().find(|a| a.kind == "epub"))) }
    else { Ok(preferred) }
}

/// 深链阅读器只接受本机 PDF 或 EPUB。
fn validate_readable(att: &AttachmentSnapshot) -> Result<(), String> {
    let path = Path::new(&att.path);
    let compatible = matches!(att.kind.as_str(), "pdf" | "epub")
        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(&att.kind));
    if !compatible { return Err("指定附件没有可定位的本地 PDF 或 EPUB 文件".into()); }
    litboard_agent::file_tools::session_links::checked_link_file(path).map(|_| ()).map_err(|e| e.to_string())
}
