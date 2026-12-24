//! 根据稳定标识打开检索命中的附件、页码、章节或笔记。

use super::{AppState, DispatchEffects};
use litboard_types::PaperId;
use litboard_ui::{EntityHitView, LibraryScope, ResultViewMode, RightPanelTab};
use std::collections::BTreeSet;

impl AppState {
    /// 全库统计与引用键搜索共用范围重置。
    fn reset_search_scope(&mut self) {
        self.return_to_library();
        self.reset_filters();
        self.view.scope = LibraryScope::All;
        self.view.result_view = ResultViewMode::Papers;
    }

    /// 点击同一年只撤销年份筛选。
    pub(super) fn select_chart_year(&mut self, year: i64) {
        if self.view.selected_year == Some(year) {
            self.view.selected_year = None;
        } else {
            self.reset_search_scope();
            self.view.selected_year = Some(year);
        }
        self.rebuild_focused_library();
    }

    /// 按完整键精确查询并报告未命中项。
    pub(super) fn search_bibkeys(&mut self, keys: Vec<String>, fx: &mut DispatchEffects) {
        let keys: BTreeSet<_> = keys.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
        if keys.is_empty() { fx.toast = Some("请输入至少一个 bibkey".into()); return; }
        self.reset_search_scope();
        self.view.search_query = keys.iter().cloned().collect::<Vec<_>>().join(", ");
        self.view.exact_bibkeys = keys;
        self.rebuild_focused_library();
        let found: BTreeSet<_> = self.view.visible_papers.iter().map(|p| p.citekey.trim().to_lowercase()).collect();
        let missing: Vec<_> = self.view.exact_bibkeys.difference(&found).cloned().collect();
        let mut status = format!("找到 {} 篇", self.view.visible_papers.len());
        if !missing.is_empty() { status.push_str(&format!("，未找到 {}", missing.join(", "))); }
        fx.toast = Some(status);
    }

    /// 下钻对象匹配但文献不匹配时只解除文本条件。
    pub(super) fn show_search_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        if !self.view.visible_papers.iter().any(|p| &p.id == id) {
            self.view.search_query.clear();
            self.view.exact_bibkeys.clear();
            self.rebuild_focused_library();
        }
        if !self.view.visible_papers.iter().any(|p| &p.id == id) {
            fx.toast = Some("该文献已不在当前范围".into());
            return;
        }
        self.handle_select_paper(Some(id.clone()));
        self.view.result_view = ResultViewMode::Papers;
        self.view.entity_hits.clear();
    }

    /// 只允许当前查询仍然返回的实体触发跳转。
    pub(super) fn open_search_hit(&mut self, hit: &EntityHitView, fx: &mut DispatchEffects) {
        if !self.view.entity_hits.contains(hit) {
            fx.toast = Some("检索结果已更新，请重新选择".into());
            return;
        }
        match (self.view.result_view, hit.paper_id.as_ref()) {
            (ResultViewMode::Attachments, Some(id)) => self.handle_open_attachment(id, &hit.entity_id, fx),
            (ResultViewMode::Annotations, Some(id)) => self.open_annotation_hit(id, hit, fx),
            (ResultViewMode::Notes, _) => self.edit_note_hit(hit, fx),
            _ => {}
        }
    }

    /// 从原记录读取页码或 EPUB CFI，避免依赖显示文本。
    fn open_annotation_hit(&mut self, id: &PaperId, hit: &EntityHitView, fx: &mut DispatchEffects) {
        let Some(ann) = self.workspace_ref().papers.iter()
            .find(|p| &p.id == id && p.deleted_at.is_none())
            .and_then(|p| p.pdf_annotations.iter().find(|a| a.id == hit.entity_id)) else { return };
        let location = ann.position.clone();
        let file = hit.attachment_id.as_deref();
        if let Some(att) = file { self.handle_open_attachment(id, att, fx); }
        else { self.open_paper_reader(id, fx); }
        let Some(tab) = self.view.reader_tabs.iter().find(|t| {
            Some(&t.id) == self.view.active_tab_id.as_ref() && &t.paper_id == id
                && file.is_none_or(|f| f == t.attachment_id)
        }) else { return };
        let tab_id = tab.id.clone();
        if tab.kind == "EPUB" {
            let anchor = location.text_anchor.as_ref().map(crate::epub_ops::navigation::text_anchor);
            let page = location.page_index.and_then(|i| usize::try_from(i).ok()).unwrap_or(0);
            self.locate_epub_anchor(&tab_id, page, location.cfi.as_deref().unwrap_or_default(), anchor.as_ref(), false);
            self.persist_reader_position(&tab_id);
        } else if let Some(page) = location.page_index {
            self.reader_jump_page(&tab_id, (page.max(0) as usize).saturating_add(1));
        }
        self.view.right_panel = RightPanelTab::AnnotationsNotes;
        self.view.right_sidebar_collapsed = false;
    }

    /// 打开右侧笔记编辑器，不覆盖已有草稿。
    fn edit_note_hit(&mut self, hit: &EntityHitView, fx: &mut DispatchEffects) {
        self.open_note_editor(hit.paper_id.as_ref(), &hit.entity_id, fx);
    }

    /// 定位笔记并保留正在编辑的草稿。
    fn open_note_editor(&mut self, paper_id: Option<&PaperId>, note_id: &str, fx: &mut DispatchEffects) {
        let editing = self.view.agent.notes_extra.editing_note_id.as_deref();
        if editing.is_some_and(|id| id != note_id) {
            fx.toast = Some("请先保存或取消正在编辑的笔记".into());
            return;
        }
        let reuse = editing.is_some();
        let Some(note) = self.workspace_ref().notes.iter()
            .find(|n| n.id == note_id && n.paper_id == paper_id.map(PaperId::as_str).unwrap_or("") && n.deleted_at.is_none()).cloned() else { return };
        if let Some(id) = paper_id {
            if self.view.visible_papers.iter().any(|p| &p.id == id) { self.handle_select_paper(Some(id.clone())); }
            else { self.show_search_paper(id, fx); }
            if self.view.selected_paper().is_none_or(|p| &p.id != id) { return; }
        }
        self.sync_advanced_notes();
        if !reuse && !self.begin_inline_note_edit(paper_id, note_id, fx) { return; }
        let panel = &mut self.view.agent.notes_extra;
        panel.active_tab = u8::from(note.paper_id.is_empty());
        if panel.active_tab == 1 { panel.selected_topic_id = Some(note.id.clone()); }
        self.view.right_panel = RightPanelTab::AnnotationsNotes;
        self.view.right_sidebar_collapsed = false;
    }
}
