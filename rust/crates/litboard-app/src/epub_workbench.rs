//! 电子书批注导航、摘录写入及选中笔记导出请求。

use super::navigation::text_anchor;
use crate::actions_library::now_millis;
use crate::excerpt_sync::{ParsedExcerpt, parse_excerpts};
use crate::reader_services::attachment_annotations;
use crate::reader_workbench_ops::annotation_block;
use crate::state::{AppState, DispatchEffects};
use litboard_model::NoteSnapshot;
use litboard_types::PaperId;
use litboard_ui::{ReaderTabView, epub_reader::EpubAction};

impl AppState {
    /// 在完整标签仍可访问时处理工作台动作。
    pub(crate) fn handle_epub_workbench(&mut self, tab_id: &str, action: &EpubAction, fx: &mut DispatchEffects) -> bool {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id && t.kind == "EPUB").cloned() else { return true };
        match action {
            EpubAction::CloseTab => self.close_workspace_tab(&litboard_ui::WorkspaceTab::Reader(tab_id.to_owned()), fx),
            EpubAction::FocusAnnotation(id) => self.focus_epub_annotation(&tab, id, fx),
            EpubAction::AnnotationsToNote(ids) => self.epub_annotations_to_note(&tab, Some(ids), fx),
            EpubAction::SummarizeAnnotations => self.epub_annotations_to_note(&tab, None, fx),
            EpubAction::SelectionToNote => self.epub_selection_to_note(&tab, fx),
            EpubAction::CreateNote(title) => self.create_epub_workbench_note(&tab.paper_id, title, fx),
            EpubAction::RequestNoteExport(note_id) => self.request_epub_note_export(&tab, note_id, fx),
            _ => return false,
        }
        true
    }

    /// 从当前附件寻找批注的原文锚点。
    fn focus_epub_annotation(&mut self, tab: &ReaderTabView, id: &str, fx: &mut DispatchEffects) {
        let Some(paper) = self.find_paper_clone(&tab.paper_id) else { return };
        let Some(ann) = attachment_annotations(&paper, &tab.attachment_id).find(|a| a.id == id) else { return };
        let cfi = ann.position.cfi.as_deref().unwrap_or_default();
        let anchor = ann.position.text_anchor.as_ref().map(text_anchor);
        if self.locate_epub_anchor(&tab.id, 0, cfi, anchor.as_ref(), true) {
            self.persist_reader_position(&tab.id);
        } else {
            fx.toast = Some("EPUB 批注原文已变更，无法定位".into());
        }
    }

    /// 汇总或追加本附件所选批注。
    fn epub_annotations_to_note(&mut self, tab: &ReaderTabView, ids: Option<&[String]>, fx: &mut DispatchEffects) {
        let Some(paper) = self.find_paper_clone(&tab.paper_id) else { return };
        let mut annotations = attachment_annotations(&paper, &tab.attachment_id)
            .filter(|a| ids.is_none_or(|ids| ids.contains(&a.id))).collect::<Vec<_>>();
        annotations.sort_by(|a, b| litboard_reader_epub::compare_cfi(
            a.position.cfi.as_deref().unwrap_or_default(), b.position.cfi.as_deref().unwrap_or_default(),
        ));
        let blocks = annotations.iter().map(|a| annotation_block(&paper, a)).collect::<Vec<_>>();
        let title = if ids.is_none() { format!("《{}》批注笔记", tab.title) } else { "阅读笔记".into() };
        if self.append_epub_blocks(&tab.paper_id, &title, blocks, ids.is_none(), fx) {
            for a in annotations { self.view.reader_workbench.selected_annotation_ids.remove(&a.id); }
        }
    }

    /// 将当前选区作为可回跳摘录保存。
    fn epub_selection_to_note(&mut self, tab: &ReaderTabView, fx: &mut DispatchEffects) {
        if self.view.active_tab_id.as_deref() != Some(&tab.id) { return; }
        let Some(view) = self.view.reader_workbench.epub_views.get(&tab.id).filter(|v| v.popover_open) else { return };
        let Some(block) = self.reader_excerpt_block(&tab.paper_id, &view.selected_text, &view.popover_comment) else { return };
        if self.append_epub_blocks(&tab.paper_id, "阅读笔记", vec![block], false, fx)
            && let Some(view) = self.view.reader_workbench.epub_views.get_mut(&tab.id) {
            view.popover_open = false;
        }
    }

    /// 保存选中笔记并同步编辑器。
    fn append_epub_blocks(
        &mut self, paper_id: &PaperId, title: &str, blocks: Vec<String>, new: bool, fx: &mut DispatchEffects,
    ) -> bool {
        if blocks.is_empty() { return false; }
        let mut note = if new { self.new_epub_note(paper_id, title) } else {
            match self.reader_note_target(paper_id, None) {
                Ok(note) => note.unwrap_or_else(|| self.new_epub_note(paper_id, title)),
                Err(err) => { fx.toast = Some(err); return false; }
            }
        };
        let Some(content) = merge_epub_blocks(&self.editor_text(&note), blocks) else {
            fx.toast = Some("所选摘录已经在当前笔记中".into());
            return false;
        };
        self.set_note_text(&mut note, &content);
        note.updated_at = now_millis();
        let id = note.id.clone();
        if !self.persist_reader_note(note, fx) { return false; }
        self.select_workbench_note(id);
        self.view.right_sidebar_collapsed = false;
        self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
        fx.toast = Some("已加入阅读笔记".into());
        true
    }

    /// 新建文献笔记并移交编辑焦点。
    fn create_epub_workbench_note(&mut self, paper_id: &PaperId, title: &str, fx: &mut DispatchEffects) {
        let mut note = self.new_epub_note(paper_id, title);
        note.content = format!("# {title}\n\n");
        let id = note.id.clone();
        if self.persist_reader_note(note, fx) {
            self.select_workbench_note(id);
            fx.toast = Some("已新建阅读笔记".into());
        }
    }

    /// 建立独立的电子书 Markdown 笔记。
    fn new_epub_note(&mut self, paper_id: &PaperId, title: &str) -> NoteSnapshot {
        let now = now_millis();
        NoteSnapshot {
            id: format!("note_epub_{now}_{}", self.next_seq()), paper_id: paper_id.as_str().into(),
            source_library_id: None, zotero_key: None, title: title.into(), content: String::new(),
            format: "markdown".into(), source_markdown: None, source_html: None, source_meta: None,
            assets: None, created_at: now, updated_at: now, deleted_at: None,
        }
    }

    /// 保存对话框开启时冻结笔记身份。
    fn request_epub_note_export(&mut self, tab: &ReaderTabView, note_id: &str, fx: &mut DispatchEffects) {
        if !self.workspace_ref().notes.iter().any(|n| n.id == note_id
            && crate::reader_workbench_ops::belongs_to_reader(n, &tab.paper_id)) { return; }
        if let Some(view) = self.view.reader_workbench.epub_views.get_mut(&tab.id) {
            view.pending_note_export = Some(note_id.into());
            fx.open_note_docx_tab_id = Some(tab.id.clone());
        }
    }
}

/// 比较摘录的附件与原文位置。
fn same_source(a: &ParsedExcerpt, b: &ParsedExcerpt) -> bool {
    a.meta.paper_id == b.meta.paper_id && a.meta.attachment_id == b.meta.attachment_id
        && if a.meta.annotation_id.is_empty() {
            b.meta.annotation_id.is_empty() && a.meta.epubcfi == b.meta.epubcfi && a.quote == b.quote
        } else { a.meta.annotation_id == b.meta.annotation_id }
}

/// 仅追加尚未收入目标笔记的摘录。
fn merge_epub_blocks(content: &str, blocks: Vec<String>) -> Option<String> {
    let mut existing = parse_excerpts(content);
    let mut out = content.to_owned();
    let mut added = false;
    for block in blocks {
        let Some(excerpt) = parse_excerpts(&block).into_iter().next() else { continue };
        if existing.iter().any(|old| same_source(old, &excerpt)) { continue; }
        if !out.is_empty() && !out.ends_with("\n\n") {
            if !out.ends_with('\n') { out.push('\n'); }
            out.push('\n');
        }
        out.push_str(&block);
        existing.push(excerpt);
        added = true;
    }
    added.then_some(out)
}
