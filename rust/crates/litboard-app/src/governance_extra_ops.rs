//! 扩展治理后端操作：已保存检索 SQLite 持久化、模板批量重命名 PDF 与清空全部数据。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use crate::state_init::empty_workspace;
use litboard_model::{SavedSearchSnapshot, WorkspaceSnapshot};
use litboard_query::parse_query;
use litboard_types::PaperId;
use litboard_ui::SavedSearchItemView;
#[path = "governance_pdf_rename.rs"]
mod pdf_rename;

/// 投影当前工作区全部未删除的已保存智能检索条目。
pub(crate) fn project_saved_searches(ws: &WorkspaceSnapshot) -> Vec<SavedSearchItemView> {
    ws.saved_searches
        .iter()
        .filter(|s| s.deleted_at.is_none() && !s.name.trim().is_empty() && !s.query.trim().is_empty())
        .map(|s| SavedSearchItemView {
            id: s.id.clone(),
            name: s.name.clone(),
            query: s.query.clone(),
        })
        .collect()
}

impl AppState {
    /// 将当前搜索表达式保存为命名智能检索并持久化到 SQLite `saved_searches` 表。
    pub(crate) fn handle_save_current_search(&mut self, name: &str, query: &str, fx: &mut DispatchEffects) {
        let (clean_name, clean_query) = (name.trim(), query.trim());
        if clean_name.is_empty() || clean_query.is_empty() {
            self.push_issue("warn", "保存检索失败：名称或表达式为空");
            return;
        }
        let now = now_millis();
        let ast_json = match parse_query(clean_query).map_err(|e| e.to_string())
            .and_then(|ast| serde_json::to_string(&ast).map_err(|e| e.to_string()))
        {
            Ok(text) => text,
            Err(e) => { fx.toast = Some(format!("检索语法有误：{e}")); return; }
        };
        let snap = SavedSearchSnapshot {
            id: format!("ss_{now}_{}", self.next_seq()),
            name: clean_name.to_owned(),
            query: clean_query.to_owned(),
            ast: ast_json,
            sort_index: self.workspace_ref().saved_searches.len() as i64,
            updated_at: now,
            deleted_at: None,
        };
        self.upsert_saved_search_quiet(snap);
        if !self.commit_governance(fx) { return; }
        fx.toast = Some(format!("已保存智能检索「{clean_name}」"));
    }

    /// 软删除指定已保存智能检索并持久化到 SQLite。
    pub(crate) fn handle_delete_saved_search(&mut self, id: &str, fx: &mut DispatchEffects) {
        let Some(mut existing) = self.workspace_ref().saved_searches.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let now = now_millis();
        existing.deleted_at = Some(now);
        existing.updated_at = now;
        self.upsert_saved_search_quiet(existing);
        if !self.commit_governance(fx) { return; }
        fx.toast = Some("已删除已保存检索".into());
    }

    /// 确认前冻结附件和显示名称。
    pub(crate) fn request_attachment_remove(&mut self, paper_id: PaperId, attachment_id: String) {
        let Some(paper) = self.find_paper_clone(&paper_id) else { return };
        let Some(attachment) = paper.attachments.iter().find(|att| att.id.as_str() == attachment_id) else { return };
        let name = if attachment.file_name.is_empty() { "附件".into() } else { attachment.file_name.clone() };
        self.view.gov.attachment_remove = Some((paper_id, attachment_id, name));
    }

    /// 二次确认后清空整个 SQLite 文献库数据并重置阅读器与选择态。
    pub(crate) fn handle_clear_all_data(&mut self, fx: &mut DispatchEffects) {
        let empty = empty_workspace();
        if let Some(svc) = &mut self.library {
            if let Err(err) = svc.replace_all(empty) {
                self.push_issue("error", format!("清空全部数据失败：{err}"));
                return;
            }
            self.sync_undo_flags(false, false);
        } else {
            self.memory_ws = empty;
            self.memory_undo.clear();
            self.memory_redo.clear();
            self.sync_undo_flags(false, false);
        }
        self.clear_workspace_readers();
        self.view.gov.checked_ids.clear();
        self.clear_filters();
        fx.toast = Some("已清空全部文献库数据".into());
    }

    /// 清库后释放所有窗口共享的阅读器。
    fn clear_workspace_readers(&mut self) {
        let ids: Vec<_> = self.view.reader_tabs.iter().map(|tab| tab.id.clone()).collect();
        for id in ids {
            self.release_reader_tab(&id);
            self.view.workspace.close(&litboard_ui::WorkspaceTab::Reader(id));
        }
        self.sync_workspace_focus();
    }

    /// 静默写入单条已保存检索记录（由调用方统一刷盘）。
    fn upsert_saved_search_quiet(&mut self, snap: SavedSearchSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_saved_search(snap);
        } else if let Some(slot) = self.memory_ws.saved_searches.iter_mut().find(|s| s.id == snap.id) {
            *slot = snap;
        } else {
            self.memory_ws.saved_searches.push(snap);
            self.mark_memory_dirty();
        }
    }
}
