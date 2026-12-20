//! 扩展治理后端操作：已保存检索 SQLite 持久化、模板批量重命名 PDF 与清空全部数据。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use crate::state_init::empty_workspace;
use litboard_model::{PaperSnapshot, SavedSearchSnapshot, WorkspaceSnapshot, normalize_paper};
use litboard_query::parse_query;
use litboard_types::PaperId;
use litboard_ui::SavedSearchItemView;
use std::path::{Path, PathBuf};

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
        let ast_json = parse_query(clean_query)
            .ok()
            .and_then(|ast| serde_json::to_string(&ast).ok())
            .unwrap_or_default();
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
        self.flush_and_rebuild();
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
        self.flush_and_rebuild();
        fx.toast = Some("已删除已保存检索".into());
    }

    /// 按安全模板批量重命名选中含本地 PDF 文献的磁盘文件并同步 SQLite 附件路径。
    pub(crate) fn handle_bulk_rename_pdfs(&mut self, template: &str, fx: &mut DispatchEffects) {
        let tpl = if template.trim().is_empty() { "{author} - {year} - {title}" } else { template.trim() };
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut renamed = 0usize;
        for pid in ids {
            let Some(mut paper) = self.find_paper_clone(&pid) else { continue };
            if rename_paper_local_pdf(&mut paper, tpl, now) {
                self.upsert_paper_quiet(paper);
                renamed += 1;
            }
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("批量重命名 PDF 完成：更新 {renamed} 篇"));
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
        self.open_docs.clear();
        self.view.reader_tabs.clear();
        self.view.active_tab_id = None;
        self.view.gov.checked_ids.clear();
        self.clear_filters();
        fx.toast = Some("已清空全部文献库数据".into());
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

/// 对单篇文献的本地 PDF 文件执行模板重命名并同步更新 `attachments` 与遗留 `pdf_path`。
fn rename_paper_local_pdf(paper: &mut PaperSnapshot, template: &str, now: i64) -> bool {
    let old_path_str = paper
        .attachments.iter().find(|a| a.kind == "pdf" && !a.path.is_empty()).map(|a| a.path.clone())
        .or_else(|| (!paper.pdf_path.is_empty()).then(|| paper.pdf_path.clone()));
    let Some(raw_old) = old_path_str else { return false };
    let old_path = PathBuf::from(&raw_old);
    if !old_path.is_file() {
        return false;
    }
    let Some(parent) = old_path.parent() else { return false };
    let stem = render_safe_pdf_stem(paper, template);
    let target = resolve_unique_pdf_path(parent, &stem, &old_path);
    if target == old_path {
        return false;
    }
    if std::fs::rename(&old_path, &target).is_err() {
        return false;
    }
    let new_path_str = target.to_string_lossy().into_owned();
    let new_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("paper.pdf").to_owned();
    for att in &mut paper.attachments {
        if att.kind == "pdf" && att.path == raw_old {
            att.path = new_path_str.clone();
            att.file_name = new_name.clone();
        }
    }
    paper.pdf_path = new_path_str;
    paper.pdf_file_name = new_name;
    paper.updated_at = now;
    normalize_paper(paper);
    true
}

/// 渲染 `{author} - {year} - {title}` 模板并做跨平台文件名安全消毒。
fn render_safe_pdf_stem(paper: &PaperSnapshot, template: &str) -> String {
    let author = paper.authors.first().map(String::as_str).unwrap_or("Unknown");
    let year = paper.year.map(|y| y.to_string()).unwrap_or_else(|| "nd".into());
    let raw = template
        .replace("{author}", author)
        .replace("{year}", &year)
        .replace("{title}", &paper.title);
    let cleaned: String = raw
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
        .collect();
    let collapsed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches([' ', '.']);
    let capped: String = trimmed.chars().take(120).collect();
    if capped.is_empty() { format!("paper_{}", paper.id.as_str()) } else { capped }
}

/// 在目标目录下避免同名冲突，生成唯一 `.pdf` 目标路径。
fn resolve_unique_pdf_path(dir: &Path, stem: &str, current: &Path) -> PathBuf {
    let first = dir.join(format!("{stem}.pdf"));
    if first == current || !first.exists() {
        return first;
    }
    for idx in 2..=999 {
        let cand = dir.join(format!("{stem} ({idx}).pdf"));
        if cand == current || !cand.exists() {
            return cand;
        }
    }
    dir.join(format!("{stem}_renamed.pdf"))
}
