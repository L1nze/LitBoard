//! 阅读器右侧工作台批注全生命周期（删、改评论、增删标签、多选批量入笔记）与内嵌笔记更新操作。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{AnnotationSnapshot, NoteSnapshot, normalize_paper, normalize_workspace};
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

    /// 将独立 EPUB 视图动作转发至 `dispatch_epub_action`（安全拆借文档与 TTS 控制器）。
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
        let closed = matches!(action, litboard_ui::epub_reader::EpubAction::CloseTab);
        if let crate::tools_bridge::LoadedReaderDoc::Epub(ref epub) = doc {
            self.dispatch_epub_action(epub, &mut view, &mut tts, action, fx);
        }
        self.epub_tts = tts;
        if !closed {
            self.open_docs.insert(tab_id.to_owned(), doc);
            self.view.reader_workbench.epub_views.insert(tab_id.to_owned(), view);
        }
    }

    /// 将当前工作区所有批注的标签与 1 基页码同步到 `UiViewState` 映射表（零触碰 `reader_services.rs`）。
    pub(crate) fn sync_annotation_meta_maps(&mut self) {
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

    /// 将多选批注按原文顺序格式化为 Markdown 并追加到目标笔记（或新建独立笔记）。
    fn handle_batch_annotations_to_note(
        &mut self, pid: &PaperId, ann_ids: &[String], target_note_id: Option<&str>, fx: &mut DispatchEffects,
    ) {
        let Some(paper) = (!ann_ids.is_empty()).then(|| self.find_paper_clone(pid)).flatten() else { return };
        let chosen: Vec<&AnnotationSnapshot> = paper.pdf_annotations.iter().filter(|a| ann_ids.iter().any(|id| id == &a.id)).collect();
        if chosen.is_empty() { return; }
        let (block, now) = (format_annotations_markdown(&chosen), now_millis());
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

/// 将多条批注格式化为可读 Markdown 摘录块（含页码、标签与评论）。
fn format_annotations_markdown(anns: &[&AnnotationSnapshot]) -> String {
    let mut out = String::new();
    for ann in anns {
        let page = ann.position.page_index.map(|i| format!("第 {} 页", i + 1)).unwrap_or_else(|| "EPUB".into());
        let tag_str = if ann.tags.is_empty() {
            String::new()
        } else {
            format!(" · {}", ann.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "))
        };
        out.push_str(&format!("- **[{page}{tag_str}]**\n  > {}\n", ann.text.trim()));
        if !ann.comment.trim().is_empty() {
            out.push_str(&format!("  - 评论：{}\n", ann.comment.trim()));
        }
    }
    out
}
