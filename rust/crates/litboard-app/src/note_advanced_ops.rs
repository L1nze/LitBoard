//! 高级笔记与 AI 上下文动作实现：跨文献主题笔记 CRUD、过期摘录同步、`litboard://` 深链跳转与实时上下文注入。

use crate::actions_library::now_millis;
use crate::excerpt_sync::{
    ExcerptStatus, adopt_excerpt_update, detect_stale_excerpts, find_live_annotation,
    keep_excerpt_current, parse_litboard_link, remove_excerpt_block,
};
use crate::state::{AppState, DispatchEffects};
use litboard_agent::ChatMessage;
use litboard_model::NoteSnapshot;
use litboard_ui::ai_state::{StaleExcerptItemView, TopicNoteItemView};
use litboard_ui::{ReaderAction, RightPanelTab};

/// 过期摘录用户处理动作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaleActionMode {
    /// 采用来源批注最新内容。
    Adopt,
    /// 保留当前摘录并消除过期提示。
    Keep,
    /// 从笔记移除已删除来源的摘录块。
    Remove,
}

impl AppState {
    /// 将附件页码加入实时阅读上下文。
    pub fn build_agent_context_preamble(&self) -> String {
        let muted = &self.view.agent.muted_context_chips;
        let mut lines = Vec::new();
        if !muted.contains("paper") && let Some(p) = self.view.selected_paper() {
            lines.push(format!("- 当前选中文献：《{}》(ID: {}, 链接: litboard://paper/{})", p.title, p.id.as_str(), p.id.as_str()));
        }
        if let Some(tab) = self.active_reader_tab_view() {
            let page = tab.page_index + 1;
            if !muted.contains("page") {
                lines.push(format!("- 正在阅读：《{}》第 {page}/{} 页 (litboard://paper/{}?page={page}&att={})", tab.title, tab.page_count.max(1), tab.paper_id.as_str(), tab.attachment_id));
            }
            let excerpt = tab.excerpt_text.trim();
            if !muted.contains("selection") && !excerpt.is_empty() {
                let clipped: String = excerpt.chars().take(1200).collect();
                lines.push(format!("- 已划选内容（第 {page} 页）：「{clipped}」"));
            }
        }
        if lines.is_empty() { String::new() } else { format!("\n[当前实时阅读上下文]\n{}", lines.join("\n")) }
    }

    /// 将当前未静音上下文前言附加到即将发往 LLM 的最新用户消息上（不污染持久化对话记录）。
    pub(crate) fn enrich_history_with_context(&self, history: &mut [ChatMessage]) {
        let ctx = self.build_agent_context_preamble();
        if ctx.is_empty() { return; }
        if let Some(last) = history.last_mut().filter(|m| m.role == "user") {
            last.content = format!("{ctx}\n\n{}", last.content);
        }
    }

    /// 切换指定上下文胶囊（`paper` / `page` / `selection`）的附带/静音状态。
    pub(crate) fn toggle_context_chip(&mut self, chip_key: &str, fx: &mut DispatchEffects) {
        let muted = &mut self.view.agent.muted_context_chips;
        let enabled = if muted.contains(chip_key) { muted.remove(chip_key); true } else { muted.insert(chip_key.to_owned()); false };
        fx.toast = Some(if enabled { format!("已重新附带上下文：{chip_key}") } else { format!("已排除上下文：{chip_key}") });
    }

    /// 按链接指定的附件和位置跳转。
    pub(crate) fn jump_to_litboard_link(&mut self, raw_url: &str, fx: &mut DispatchEffects) {
        let url = raw_url.replace("?att=", "?attachment=").replace("&att=", "&attachment=");
        let Some(target) = parse_litboard_link(&url) else {
            fx.toast = Some(format!("无效的 litboard 链接：{raw_url}"));
            return;
        };
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == target.paper_id).cloned() else {
            fx.toast = Some(format!("未找到目标文献：{}", target.paper_id));
            return;
        };
        if let Some(pos) = self.view.visible_papers.iter().position(|r| r.id == paper.id) {
            self.view.selected_row = Some(pos);
        }
        if let Some(att) = target.attachment_id.as_deref() { self.handle_open_attachment(&paper.id, att, fx); }
        else { self.open_paper_reader(&paper.id, fx); }
        let Some(tab) = self.active_reader_tab_view().filter(|t| t.paper_id == paper.id && target.attachment_id.as_ref().is_none_or(|att| *att == t.attachment_id)) else { return };
        let tab_id = tab.id.clone();
        if let Some(cfi) = target.epubcfi.filter(|_| tab.kind == "EPUB") {
            self.locate_epub(&tab_id, tab.page_index, &cfi);
            self.persist_reader_position(&tab_id);
        } else if let Some(page_1based) = target.page_1based {
            self.dispatch_reader(ReaderAction::JumpToPage { tab_id, page_1based }, fx);
            fx.toast = Some(format!("已跳转至《{}》第 {page_1based} 页", paper.title));
        } else {
            fx.toast = Some(format!("已打开《{}》", paper.title));
        }
    }

    /// 同步所有跨文献主题笔记（`paper_id == ""`）与当前可见笔记的过期摘录告警。
    pub fn sync_advanced_notes(&mut self) {
        let ws = self.workspace_ref();
        let selected_pid = self.view.selected_paper().map(|p| p.id.as_str().to_owned());
        let topics: Vec<TopicNoteItemView> = ws.notes.iter()
            .filter(|n| n.deleted_at.is_none() && n.paper_id.is_empty())
            .map(|n| TopicNoteItemView { id: n.id.clone(), title: n.title.clone(), content: n.content.clone() })
            .collect();
        let mut stale_items = Vec::new();
        for note in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
            let relevant = note.paper_id.is_empty() || selected_pid.as_deref() == Some(note.paper_id.as_str());
            if !relevant { continue; }
            for rep in detect_stale_excerpts(&note.content, ws) {
                let first_line = rep.excerpt.quote.lines().next().unwrap_or("").chars().take(42).collect();
                stale_items.push(StaleExcerptItemView {
                    note_id: note.id.clone(), annotation_id: rep.excerpt.meta.annotation_id,
                    status: match rep.status { ExcerptStatus::Deleted => "deleted", _ => "changed" }.into(),
                    preview: first_line, locate_url: rep.locate_url,
                });
            }
        }
        let extra = &mut self.view.agent.notes_extra;
        extra.topic_notes = topics;
        if extra.selected_topic_id.as_deref().is_none_or(|id| !extra.topic_notes.iter().any(|t| t.id == id)) {
            extra.selected_topic_id = extra.topic_notes.first().map(|t| t.id.clone());
        }
        extra.stale_items = stale_items;
        extra.synced = true;
        extra.synced_paper_id = selected_pid;
    }

    /// 新建跨文献主题笔记（`paper_id = ""`）并持久化到 SQLite。
    pub(crate) fn handle_create_topic_note(&mut self, title: String, content: String, fx: &mut DispatchEffects) {
        let clean_title = if title.trim().is_empty() { "未命名主题笔记".to_owned() } else { title.trim().to_owned() };
        let now = now_millis();
        let note_id = format!("note_topic_{now}_{}", self.next_seq());
        let note = NoteSnapshot {
            id: note_id.clone(), paper_id: String::new(), source_library_id: None, zotero_key: None,
            title: clean_title.clone(), content, format: "markdown".into(),
            source_markdown: None, source_html: None, source_meta: None, assets: None,
            created_at: now, updated_at: now, deleted_at: None,
        };
        self.upsert_note_quiet(note);
        self.flush_and_rebuild();
        self.view.agent.notes_extra.active_tab = 1;
        self.view.agent.notes_extra.selected_topic_id = Some(note_id);
        self.view.right_panel = RightPanelTab::AnnotationsNotes;
        self.sync_advanced_notes();
        fx.toast = Some(format!("已新建主题笔记「{clean_title}」"));
    }

    /// 更新指定笔记（本篇关联笔记或跨文献主题笔记）的标题与 Markdown 正文。
    pub(crate) fn handle_update_note(&mut self, note_id: &str, title: String, content: String, fx: &mut DispatchEffects) {
        let Some(mut note) = self.workspace_ref().notes.iter().find(|n| n.id == note_id && n.deleted_at.is_none()).cloned() else {
            fx.toast = Some("未找到待更新的笔记".into());
            return;
        };
        if !title.trim().is_empty() { note.title = title.trim().to_owned(); }
        note.content = content;
        note.updated_at = now_millis();
        self.upsert_note_quiet(note);
        self.flush_and_rebuild();
        self.view.agent.notes_extra.editing_note_id = None;
        self.sync_advanced_notes();
        fx.toast = Some("笔记内容已保存".into());
    }

    /// 软删除指定笔记并持久化。
    pub(crate) fn handle_delete_note(&mut self, note_id: &str, fx: &mut DispatchEffects) {
        let Some(mut note) = self.workspace_ref().notes.iter().find(|n| n.id == note_id && n.deleted_at.is_none()).cloned() else { return };
        let now = now_millis();
        note.deleted_at = Some(now);
        note.updated_at = now;
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            self.upsert_note_quiet(note);
            self.mark_memory_dirty();
        }
        if self.view.reader_workbench.active_note_id.as_deref() == Some(note_id) {
            self.view.reader_workbench.active_note_id = None;
            self.view.reader_workbench.note_draft_content.clear();
        }
        if self.view.agent.notes_extra.editing_note_id.as_deref() == Some(note_id) {
            self.view.agent.notes_extra.editing_note_id = None;
        }
        self.rebuild_projection();
        self.sync_advanced_notes();
        fx.toast = Some("已删除笔记（可 Ctrl+Z 撤销）".into());
    }

    /// 对过期/来源已删除的摘录执行「采用更新」「保留」或「移除摘录」并落盘 SQLite。
    pub(crate) fn handle_stale_excerpt_action(&mut self, note_id: &str, ann_id: &str, mode: StaleActionMode, fx: &mut DispatchEffects) {
        let Some(mut note) = self.workspace_ref().notes.iter().find(|n| n.id == note_id && n.deleted_at.is_none()).cloned() else { return };
        let next_content = match mode {
            StaleActionMode::Adopt => find_live_annotation(self.workspace_ref(), &note.paper_id, ann_id)
                .and_then(|ann| adopt_excerpt_update(&note.content, ann_id, ann)),
            StaleActionMode::Keep => find_live_annotation(self.workspace_ref(), &note.paper_id, ann_id)
                .and_then(|ann| keep_excerpt_current(&note.content, ann_id, ann.updated_at)),
            StaleActionMode::Remove => remove_excerpt_block(&note.content, ann_id),
        };
        let Some(updated) = next_content else { return };
        note.content = updated;
        note.updated_at = now_millis();
        self.upsert_note_quiet(note);
        self.flush_and_rebuild();
        self.sync_advanced_notes();
        fx.toast = Some(match mode {
            StaleActionMode::Adopt => "已采用来源批注最新更新",
            StaleActionMode::Keep => "已保留当前摘录内容",
            StaleActionMode::Remove => "已从笔记移除失效摘录",
        }.into());
    }

    /// 返回当前激活阅读标签页只读引用。
    fn active_reader_tab_view(&self) -> Option<&litboard_ui::ReaderTabView> {
        let id = self.view.active_tab_id.as_deref()?;
        self.view.reader_tabs.iter().find(|t| t.id == id)
    }
}
