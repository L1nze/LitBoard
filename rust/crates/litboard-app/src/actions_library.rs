//! 文献库写操作与持久化实现：增删改、恢复、目录创建、笔记写入、导入与撤销重做。

use crate::state::{AppState, DispatchEffects};
use crate::synthetic::build_synthetic_workspace;
use litboard_import::{import_bibtex, import_json, import_ris};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, normalize_paper, normalize_workspace,
};
use litboard_types::PaperId;
use litboard_ui::{AddPaperDraft, EditPaperDraft};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// 获取当前 Unix 毫秒时间戳。
pub(crate) fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as i64)
}

impl AppState {
    /// 新增文献（支持 DOI/标题快捷输入与完整手工录入）并持久化。
    pub(crate) fn handle_add_paper(&mut self, draft: AddPaperDraft, fx: &mut DispatchEffects) {
        let raw_title = if !draft.title.trim().is_empty() { draft.title.trim() } else { draft.quick_input.trim() };
        if raw_title.is_empty() {
            fx.toast = Some("请输入标题或 DOI 后再添加".into());
            return;
        }
        let now = now_millis();
        let id = PaperId::new(format!("p_add_{now}_{}", self.next_seq())).expect("paper id");
        let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{}"}}"#, id.as_str())).expect("paper");
        p.title = raw_title.to_owned();
        p.authors = split_list(&draft.authors);
        p.year = draft.year.trim().parse::<i64>().ok();
        p.venue = draft.venue.trim().to_owned();
        p.doi = if !draft.doi.trim().is_empty() { draft.doi.trim().to_owned() } else if draft.quick_input.contains("10.") { draft.quick_input.trim().to_owned() } else { String::new() };
        p.added_at = now;
        p.updated_at = now;
        normalize_paper(&mut p);
        self.upsert_paper_and_persist(p);
        self.view.add_draft = AddPaperDraft::default();
        fx.toast = Some("已添加新文献".into());
    }

    /// 保存右侧完整 16 字段编辑（含空标题拦截、citekey 钉住与碰撞拒绝）。
    pub(crate) fn handle_save_edits(&mut self, draft: EditPaperDraft, fx: &mut DispatchEffects) {
        let Some(pid) = draft.paper_id.clone() else { return };
        if draft.title.trim().is_empty() {
            self.view.detail_editing = true;
            fx.toast = Some("标题不能为空".into());
            return;
        }
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| p.id == pid).cloned() else { return };
        let new_key = draft.citekey.trim();
        if !new_key.is_empty() && !new_key.eq_ignore_ascii_case(&paper.key) && self.has_citekey_conflict(&pid, new_key) {
            self.view.detail_editing = true;
            fx.toast = Some(format!("citekey 已被其他文献使用：{new_key}"));
            return;
        }
        apply_edit_draft_fields(&mut paper, &draft, new_key, now_millis());
        self.view.reader_workbench.detail_notes_paper_id = None;
        self.upsert_paper_and_persist(paper);
        fx.toast = Some("文献信息已保存".into());
    }

    /// 检查给定 citekey 是否与库内其他活跃文献冲突（忽略大小写）。
    fn has_citekey_conflict(&self, self_id: &PaperId, citekey: &str) -> bool {
        self.workspace_ref().papers.iter().any(|other| {
            other.deleted_at.is_none() && &other.id != self_id && other.key.eq_ignore_ascii_case(citekey)
        })
    }

    /// 更新指定文献的阅读状态（`unread` / `reading`）。
    pub(crate) fn handle_set_status(&mut self, pid: &PaperId, status: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        p.status = status;
        p.updated_at = now_millis();
        normalize_paper(&mut p);
        self.upsert_paper_and_persist(p);
        fx.toast = Some("阅读状态已更新".into());
    }

    /// 更新指定文献的 0–5 星级评分。
    pub(crate) fn handle_set_rating(&mut self, pid: &PaperId, rating: u8, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        p.rating = i64::from(rating.min(5));
        p.updated_at = now_millis();
        self.upsert_paper_and_persist(p);
        fx.toast = Some(format!("已设为 {rating} 星"));
    }

    /// 切换文献所属文件夹归属并落盘。
    pub(crate) fn handle_toggle_folder(&mut self, pid: &PaperId, folder_id: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        if let Some(pos) = p.folder_ids.iter().position(|f| f == &folder_id) { p.folder_ids.remove(pos); } else { p.folder_ids.push(folder_id); }
        p.updated_at = now_millis();
        self.upsert_paper_and_persist(p);
        fx.toast = Some("文件夹归属已更新".into());
    }

    /// 拖拽文献到文件夹（幂等加入目标目录并落盘）。
    pub(crate) fn handle_assign_folder(&mut self, pid: &PaperId, folder_id: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        if !p.folder_ids.iter().any(|f| f == &folder_id) {
            p.folder_ids.push(folder_id); p.updated_at = now_millis();
            self.upsert_paper_and_persist(p);
            fx.toast = Some("已拖入目标文件夹".into());
        }
    }

    /// 新建文件夹并真实写入 `WorkspaceService`。
    pub(crate) fn handle_create_folder(&mut self, name: String, parent_id: String, fx: &mut DispatchEffects) {
        let trimmed = name.trim();
        if trimmed.is_empty() { return; }
        let now = now_millis();
        let folder = FolderSnapshot {
            id: format!("f_{now}_{}", self.next_seq()), name: trimmed.to_owned(), parent_id,
            sort_index: self.workspace_ref().folders.len() as i64, updated_at: now, deleted_at: None,
        };
        if let Some(svc) = &mut self.library {
            svc.upsert_folder(folder); let _ = svc.save_incremental(); self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo(); self.memory_ws.folders.push(folder);
            self.memory_ws = normalize_workspace(self.memory_ws.clone()); self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some(format!("已创建文件夹「{trimmed}」"));
    }

    /// 新建关联独立笔记并真实持久化。
    pub(crate) fn handle_create_note(&mut self, pid: PaperId, title: String, content: String, fx: &mut DispatchEffects) {
        let now = now_millis();
        let note = NoteSnapshot {
            id: format!("note_{now}_{}", self.next_seq()),
            paper_id: pid.as_str().to_owned(),
            source_library_id: None, zotero_key: None,
            title, content, format: "markdown".into(),
            source_markdown: None, source_html: None, source_meta: None, assets: None,
            created_at: now, updated_at: now, deleted_at: None,
        };
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            self.memory_ws.notes.push(note);
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some("已保存关联笔记".into());
    }

    /// 软删除文献入回收站。
    pub(crate) fn handle_soft_delete(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        self.record_command("library:delete-paper", id.as_str());
        let now = now_millis();
        if let Some(svc) = &mut self.library {
            svc.soft_delete_paper(id.as_str(), now);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(p) = self.memory_ws.papers.iter_mut().find(|p| &p.id == id) {
                p.deleted_at = Some(now);
                p.updated_at = now;
            }
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some(format!("已移入回收站：{}", id.as_str()));
    }

    /// 从回收站恢复文献。
    pub(crate) fn handle_restore_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == id).cloned() else { return };
        p.deleted_at = None;
        p.updated_at = now_millis();
        self.upsert_paper_and_persist(p);
        fx.toast = Some("已从回收站恢复文献".into());
    }

    /// 彻底永久删除回收站文献。
    pub(crate) fn handle_purge_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        if let Some(svc) = &mut self.library {
            let _ = svc.permanent_delete_paper(id.as_str());
        } else {
            self.memory_ws.papers.retain(|p| &p.id != id);
            self.memory_ws.notes.retain(|n| n.paper_id != id.as_str());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some("已彻底删除文献".into());
    }

    /// 解析并导入粘贴的 BibTeX 文本。
    pub(crate) fn handle_paste_bibtex(&mut self, text: &str, fx: &mut DispatchEffects) {
        if text.trim().is_empty() {
            return;
        }
        let added = if let Some(svc) = &mut self.library {
            let stats = svc.import_bibtex_text(text);
            let _ = svc.save_incremental();
            stats.added
        } else {
            self.push_memory_undo();
            let stats = import_bibtex(&mut self.memory_ws, text);
            self.mark_memory_dirty();
            stats.added
        };
        self.rebuild_projection();
        fx.toast = Some(format!("BibTeX 导入完成：新增 {added} 篇"));
    }

    /// 从本地文件列表批量导入 `.pdf` / `.epub` / `.bib` / `.ris` / `.json`。
    pub fn import_local_files(&mut self, paths: &[std::path::PathBuf]) -> String {
        let mut total_added = 0usize;
        for path in paths {
            total_added += self.import_single_file(path);
        }
        if let Some(svc) = &mut self.library {
            let _ = svc.save_incremental();
        }
        self.rebuild_projection();
        self.refresh_attachment_local_flags();
        format!("已处理 {} 个文件，新增 {} 篇文献", paths.len(), total_added)
    }

    /// 导入单个本地元数据或 PDF/EPUB 文档文件。
    fn import_single_file(&mut self, path: &Path) -> usize {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if matches!(ext.as_str(), "pdf" | "epub") {
            return self.import_direct_document_file(path, &ext);
        }
        let Ok(text) = std::fs::read_to_string(path) else { return 0 };
        if let Some(svc) = &mut self.library {
            match ext.as_str() {
                "bib" | "bibtex" => svc.import_bibtex_text(&text).added,
                "ris" => svc.import_ris_text(&text).added,
                "json" => svc.import_json_text(&text).map(|s| s.added).unwrap_or(0),
                _ => 0,
            }
        } else {
            match ext.as_str() {
                "bib" | "bibtex" => import_bibtex(&mut self.memory_ws, &text).added,
                "ris" => import_ris(&mut self.memory_ws, &text).added,
                "json" => import_json(&mut self.memory_ws, &text).map(|s| s.added).unwrap_or(0),
                _ => 0,
            }
        }
    }

    /// 离线一键补全当前库中缺失的引用键与默认字段。
    pub(crate) fn handle_quick_enrich(&mut self, fx: &mut DispatchEffects) {
        let updated_count = self.enrich_missing_fields_offline();
        self.rebuild_projection();
        fx.toast = Some(format!("元数据规范化补全完成（更新 {updated_count} 篇）"));
    }

    /// 载入 36 篇演示示例文献（空库引导或菜单触发）。
    pub(crate) fn handle_load_demo(&mut self, fx: &mut DispatchEffects) {
        let demo = build_synthetic_workspace(36);
        if let Some(svc) = &mut self.library { let _ = svc.replace_all(demo); } else { self.memory_ws = demo; }
        self.rebuild_projection();
        fx.toast = Some("已载入 36 篇学术示例文献".into());
    }

    /// 执行撤销或重做并刷新投影。
    pub(crate) fn handle_undo_redo(&mut self, is_undo: bool, fx: &mut DispatchEffects) {
        let ok = if let Some(svc) = &mut self.library {
            let changed = if is_undo { svc.undo() } else { svc.redo() };
            if changed { let _ = svc.save_incremental(); }
            changed
        } else {
            self.apply_memory_undo_redo(is_undo)
        };
        if ok {
            self.rebuild_projection();
            fx.toast = Some(if is_undo { "已撤销上一步操作" } else { "已重做操作" }.into());
        }
    }
}

/// 将完整 16 字段编辑草稿写入文献快照并执行规范化。
fn apply_edit_draft_fields(paper: &mut PaperSnapshot, draft: &EditPaperDraft, new_key: &str, now: i64) {
    paper.title = draft.title.trim().to_owned();
    paper.authors = split_list(&draft.authors);
    paper.creators.clear();
    let next_year = draft.year.trim().parse::<i64>().ok();
    if next_year != paper.year {
        paper.year = next_year;
        paper.date = next_year.map(|y| y.to_string()).unwrap_or_default();
    }
    let et = draft.entry_type.trim();
    paper.entry_type = if et.is_empty() { "article".into() } else { et.to_owned() };
    paper.venue = draft.venue.trim().to_owned();
    paper.volume = draft.volume.trim().to_owned(); paper.issue = draft.issue.trim().to_owned();
    paper.pages = draft.pages.trim().to_owned(); paper.language = draft.language.trim().to_owned();
    paper.publisher = draft.publisher.trim().to_owned(); paper.issn = draft.issn.trim().to_owned();
    paper.isbn = draft.isbn.trim().to_owned(); paper.doi = draft.doi.trim().to_owned();
    paper.url = draft.url.trim().to_owned(); paper.abstract_text = draft.abstract_text.trim().to_owned();
    paper.tags = split_list(&draft.tags); paper.notes = draft.notes.clone();
    if !new_key.is_empty() && new_key != paper.key {
        paper.key = new_key.to_owned(); paper.key_pinned = true;
    } else if new_key.is_empty() {
        paper.key.clear(); paper.key_pinned = false;
    }
    paper.updated_at = now;
    normalize_paper(paper);
}

/// 按中英文逗号或分号拆分作者或标签列表。
fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}
