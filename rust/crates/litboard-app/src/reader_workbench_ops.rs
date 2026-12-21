//! 阅读器右侧工作台批注全生命周期（删、改评论、增删标签、多选批量入笔记）与内嵌笔记更新操作。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use crate::excerpt_sync::{ExcerptMeta, build_excerpt_block};
use crate::reader_services::{attachment_annotations, primary_attachment};
use litboard_model::{AnnotationSnapshot, NoteSnapshot, PaperSnapshot, normalize_paper, normalize_workspace};
use litboard_types::PaperId;
use litboard_ui::UiAction;

impl AppState {
    /// 路由 P1 工作台/全文跳页动作，其余交由多附件分发器处理。
    pub(crate) fn dispatch_p1_or_attachment(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::OpenPaperAtPage { paper_id, page_index } => self.handle_open_paper_at_page(&paper_id, page_index, fx),
            UiAction::DeletePaperAnnotation { paper_id, annotation_id } => self.handle_delete_paper_annotation(&paper_id, &annotation_id, fx),
            UiAction::UpdateAnnotationComment { paper_id, annotation_id, comment } => self.handle_update_annotation_comment(&paper_id, &annotation_id, comment, fx),
            UiAction::AddAnnotationTag { paper_id, annotation_id, tag } => self.handle_add_annotation_tag(&paper_id, &annotation_id, tag, fx),
            UiAction::RemoveAnnotationTag { paper_id, annotation_id, tag } => self.handle_remove_annotation_tag(&paper_id, &annotation_id, &tag, fx),
            UiAction::BatchAnnotationsToNote { paper_id, annotation_ids, target_note_id } => {
                self.handle_batch_annotations_to_note(&paper_id, &annotation_ids, target_note_id.as_deref(), fx)
            }
            UiAction::UpdateNoteContent { note_id, content } | UiAction::UpdateNote { note_id, content } => {
                self.handle_update_note_content(&note_id, content, fx)
            }
            UiAction::Epub { tab_id, action } => self.handle_epub_ui_action(&tab_id, action, fx),
            other => self.dispatch_attachment_action(other, fx),
        }
    }

    /// 分发章节动作并保存位置变化。
    fn handle_epub_ui_action(&mut self, tab_id: &str, action: litboard_ui::epub_reader::EpubAction, fx: &mut DispatchEffects) {
        let Some(mut view) = self.view.reader_workbench.epub_views.remove(tab_id) else { return };
        let Some(doc) = self.open_docs.remove(tab_id) else {
            self.view.reader_workbench.epub_views.insert(tab_id.to_owned(), view);
            return;
        };
        let mut tts = std::mem::replace(
            &mut self.epub_tts,
            crate::epub_ops::EpubTtsController::new(std::sync::Arc::new(crate::epub_ops::WindowsSapiTtsBackend::new())),
        );
        let previous = (view.chapter_index, view.selected_cfi.clone());
        let closed = matches!(action, litboard_ui::epub_reader::EpubAction::CloseTab);
        if let crate::tools_bridge::LoadedReaderDoc::Epub(ref epub) = doc {
            self.dispatch_epub_action(epub, &mut view, &mut tts, action, fx);
        }
        self.epub_tts = tts;
        if !closed {
            self.open_docs.insert(tab_id.to_owned(), doc);
            let moved = previous.0 != view.chapter_index || previous.1 != view.selected_cfi;
            self.view.reader_workbench.epub_views.insert(tab_id.to_owned(), view);
            if moved { self.sync_epub_position(tab_id); self.persist_reader_position(tab_id); }
        }
    }

    /// 重建投影后逐标签隔离附件批注。
    pub(crate) fn sync_annotation_meta_maps(&mut self) {
        let tabs: Vec<_> = self.view.reader_tabs.iter().map(|t| (t.id.clone(), t.paper_id.clone())).collect();
        for (id, pid) in tabs { self.sync_reader_tab_annotations(&id, &pid); }
        self.view.annotation_tags.clear();
        self.view.annotation_pages.clear();
        let ws = self.library.as_ref().map_or(&self.memory_ws, litboard_library::WorkspaceService::workspace);
        for p in &ws.papers {
            for ann in &p.pdf_annotations {
                if !ann.tags.is_empty() {
                    self.view.annotation_tags.insert(ann.id.clone(), ann.tags.clone());
                }
                if let Some(p0) = ann.position.page_index.and_then(|i| usize::try_from(i).ok()) {
                    self.view.annotation_pages.insert(ann.id.clone(), p0 + 1);
                }
            }
        }
    }

    /// 删除单条批注（持久化至 SQLite、支持完整撤销并同步阅读标签页叠层）。
    fn handle_delete_paper_annotation(&mut self, pid: &PaperId, ann_id: &str, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        let before = paper.pdf_annotations.len();
        paper.pdf_annotations.retain(|a| a.id != ann_id);
        if paper.pdf_annotations.len() == before {
            return;
        }
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        self.upsert_paper_and_persist(paper);
        self.sync_tabs_for_paper(pid);
        self.view.reader_workbench.selected_annotation_ids.remove(ann_id);
        fx.toast = Some("已删除批注（可撤销）".into());
    }

    /// 行内更新单条批注评论备注并持久化。
    fn handle_update_annotation_comment(&mut self, pid: &PaperId, ann_id: &str, comment: String, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        let now = now_millis();
        let Some(ann) = paper.pdf_annotations.iter_mut().find(|a| a.id == ann_id) else { return };
        ann.comment = comment.trim().to_owned();
        ann.updated_at = now;
        paper.updated_at = now;
        normalize_paper(&mut paper);
        self.upsert_paper_and_persist(paper);
        self.sync_tabs_for_paper(pid);
        fx.toast = Some("批注评论已保存".into());
    }

    /// 为单条批注添加标签（去重）并持久化至 SQLite。
    fn handle_add_annotation_tag(&mut self, pid: &PaperId, ann_id: &str, tag: String, fx: &mut DispatchEffects) {
        let clean = tag.trim();
        if clean.is_empty() { return; }
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        let now = now_millis();
        let Some(ann) = paper.pdf_annotations.iter_mut().find(|a| a.id == ann_id) else { return };
        if !ann.tags.iter().any(|t| t.eq_ignore_ascii_case(clean)) {
            ann.tags.push(clean.to_owned());
            ann.updated_at = now;
            paper.updated_at = now;
            normalize_paper(&mut paper);
            self.upsert_paper_and_persist(paper);
            self.sync_tabs_for_paper(pid);
            fx.toast = Some(format!("已添加批注标签 #{clean}"));
        }
    }

    /// 从单条批注移除指定标签并持久化至 SQLite。
    fn handle_remove_annotation_tag(&mut self, pid: &PaperId, ann_id: &str, tag: &str, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        let now = now_millis();
        let Some(ann) = paper.pdf_annotations.iter_mut().find(|a| a.id == ann_id) else { return };
        let before = ann.tags.len();
        ann.tags.retain(|t| t != tag);
        if ann.tags.len() == before { return; }
        ann.updated_at = now;
        paper.updated_at = now;
        normalize_paper(&mut paper);
        self.upsert_paper_and_persist(paper);
        self.sync_tabs_for_paper(pid);
        fx.toast = Some(format!("已移除批注标签 #{tag}"));
    }

    /// 追加带来源锚点的批注摘录。
    fn handle_batch_annotations_to_note(
        &mut self, pid: &PaperId, ann_ids: &[String], target_note_id: Option<&str>, fx: &mut DispatchEffects,
    ) {
        let Some(paper) = (!ann_ids.is_empty()).then(|| self.find_paper_clone(pid)).flatten() else { return };
        let chosen: Vec<&AnnotationSnapshot> = paper.pdf_annotations.iter().filter(|a| ann_ids.iter().any(|id| id == &a.id)).collect();
        if chosen.is_empty() { return; }
        let (block, now) = (format_annotations_markdown(&paper, &chosen), now_millis());
        let note = match find_target_note(self.workspace_ref(), pid, target_note_id) {
            Some(mut old) => {
                if !old.content.is_empty() && !old.content.ends_with('\n') { old.content.push('\n'); }
                old.content.push('\n'); old.content.push_str(&block); old.updated_at = now; old
            }
            None => NoteSnapshot {
                id: format!("note_batch_{now}_{}", self.next_seq()), paper_id: pid.as_str().to_owned(),
                source_library_id: None, zotero_key: None, title: format!("{} · 精选批注", paper.title),
                content: block, format: "markdown".into(), source_markdown: None, source_html: None,
                source_meta: None, assets: None, created_at: now, updated_at: now, deleted_at: None,
            },
        };
        let (nid, content) = (note.id.clone(), note.content.clone());
        self.persist_note_with_undo(note);
        (self.view.reader_workbench.active_note_id, self.view.reader_workbench.note_draft_content) = (Some(nid), content);
        self.view.reader_workbench.selected_annotation_ids.clear();
        fx.toast = Some(format!("已将 {} 条选中批注加入笔记", chosen.len()));
    }

    /// 直接摘录优先关联当前页唯一的来源。
    pub(crate) fn reader_excerpt_block(&self, pid: &PaperId, text: &str, comment: &str) -> Option<String> {
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == pid)?;
        let tab = self.view.reader_tabs.iter().find(|t| &t.paper_id == pid && Some(&t.id) == self.view.active_tab_id.as_ref());
        let att = tab.map_or_else(|| primary_attachment(paper), |t| t.attachment_id.as_str());
        let epub = tab.and_then(|t| self.view.reader_workbench.epub_views.get(&t.id));
        let page = tab.filter(|t| t.kind == "PDF").map(|t| {
            if t.selection_rects.is_empty() { t.page_index } else { t.selection_page_index }
        }).map(|p| p as i64);
        let cfi = epub.map(|v| v.selected_cfi.clone()).unwrap_or_default();
        let mut matches = attachment_annotations(paper, att).filter(|a| {
            a.text.trim() == text && a.comment.trim() == comment.trim() && a.position.page_index == page
                && a.position.cfi.as_deref().unwrap_or_default() == cfi
        });
        if let Some(ann) = matches.next() && matches.next().is_none() { return Some(annotation_block(paper, ann)); }
        let meta = ExcerptMeta {
            paper_id: pid.as_str().into(), paper_title: paper.title.clone(), attachment_id: att.to_owned(),
            page_index: page, epubcfi: cfi, ..Default::default()
        };
        Some(build_excerpt_block(&meta, text, comment))
    }

    /// 更新已有独立笔记正文（支持 SQLite 与内存模式撤销）。
    fn handle_update_note_content(&mut self, note_id: &str, content: String, fx: &mut DispatchEffects) {
        let Some(mut note) = self.workspace_ref().notes.iter()
            .find(|n| n.deleted_at.is_none() && n.id == note_id).cloned()
        else { return };
        note.content = content.clone();
        note.updated_at = now_millis();
        self.persist_note_with_undo(note);
        if self.view.reader_workbench.active_note_id.as_deref() == Some(note_id) {
            self.view.reader_workbench.note_draft_content = content;
        }
        fx.toast = Some("笔记内容已保存".into());
    }

    /// 写入单条笔记快照、压入撤销记录并重建界面投影。
    fn persist_note_with_undo(&mut self, note: NoteSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.notes.iter_mut().find(|n| n.id == note.id) {
                *slot = note;
            } else {
                self.memory_ws.notes.push(note);
            }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
    }

    /// 同步指定文献所有已打开阅读标签页的批注列表与页面高亮叠层。
    fn sync_tabs_for_paper(&mut self, pid: &PaperId) {
        let tab_ids: Vec<String> = self.view.reader_tabs.iter()
            .filter(|t| &t.paper_id == pid).map(|t| t.id.clone()).collect();
        for tid in tab_ids {
            self.sync_reader_tab_annotations(&tid, pid);
        }
    }
}

/// 按目标笔记 ID 或文献首条笔记查找待追加笔记。
fn find_target_note(
    ws: &litboard_model::WorkspaceSnapshot, pid: &PaperId, target_note_id: Option<&str>,
) -> Option<NoteSnapshot> {
    if let Some(nid) = target_note_id
        && let Some(found) = ws.notes.iter().find(|n| n.deleted_at.is_none() && n.id == nid)
    {
        return Some(found.clone());
    }
    ws.notes.iter().find(|n| n.deleted_at.is_none() && n.paper_id == pid.as_str()).cloned()
}

/// 写出可由摘录同步器解析的来源块。
pub(crate) fn annotation_block(paper: &PaperSnapshot, ann: &AnnotationSnapshot) -> String {
    let attachment = if ann.attachment_id.is_empty() { primary_attachment(paper) } else { &ann.attachment_id };
    let meta = ExcerptMeta {
        paper_id: paper.id.as_str().into(), paper_title: paper.title.clone(), attachment_id: attachment.into(),
        annotation_id: ann.id.clone(), source_updated_at: Some(ann.updated_at), page_index: ann.position.page_index,
        epubcfi: ann.position.cfi.clone().unwrap_or_default(), ..Default::default()
    };
    build_excerpt_block(&meta, &ann.text, &ann.comment)
}

/// 标题和标签留在可替换的摘录块之外。
fn format_annotations_markdown(paper: &PaperSnapshot, anns: &[&AnnotationSnapshot]) -> String {
    let mut out = String::new();
    for ann in anns {
        let page = ann.position.page_index.map(|i| format!("第 {} 页", i + 1)).unwrap_or_else(|| "EPUB".into());
        let tag_str = if ann.tags.is_empty() {
            String::new()
        } else {
            format!(" · {}", ann.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "))
        };
        out.push_str(&format!("**[{page}{tag_str}]**\n\n{}\n\n", annotation_block(paper, ann)));
    }
    out
}
