//! 文献库写操作与持久化实现：增删改、恢复、目录创建、笔记写入、导入与撤销重做。

#[path = "paper_edits.rs"]
mod paper_edits;
#[path = "paper_folder_ops.rs"]
mod paper_folder_ops;
#[path = "library_history_actions.rs"]
mod library_history_actions;
#[path = "json_restore.rs"]
pub(crate) mod json_restore;
#[path = "import_files.rs"]
mod import_files;
#[path = "add_paper_metadata.rs"]
mod add_metadata;
use add_metadata::fill_add_metadata;
use paper_edits::split_author_input;
use crate::state::{AppState, DispatchEffects};
use crate::synthetic::build_synthetic_workspace;
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, normalize_paper, normalize_workspace,
};
use litboard_types::PaperId;
use litboard_ui::AddPaperDraft;
use std::time::{SystemTime, UNIX_EPOCH};

/// 获取当前 Unix 毫秒时间戳。
pub(crate) fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as i64)
}

impl AppState {
    /// 新增文献并在保存成功后清除草稿。
    pub(crate) fn handle_add_paper(&mut self, draft: AddPaperDraft, abstract_text: &str, fx: &mut DispatchEffects) {
        let raw_title = if !draft.title.trim().is_empty() { draft.title.trim() } else { draft.quick_input.trim() };
        if raw_title.is_empty() {
            fx.toast = Some("请输入标题或 DOI 后再添加".into());
            return;
        }
        let now = now_millis();
        let id = PaperId::new(format!("p_add_{now}_{}", self.next_seq())).expect("paper id");
        let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{}"}}"#, id.as_str())).expect("paper");
        p.title = raw_title.to_owned();
        p.authors = split_author_input(&draft.authors);
        p.year = draft.year.trim().parse::<i64>().ok();
        p.venue = draft.venue.trim().to_owned();
        p.doi = if !draft.doi.trim().is_empty() { draft.doi.trim().to_owned() } else { crate::live_enrich_http::detect_doi(&draft.quick_input).unwrap_or_default() };
        fill_add_metadata(&mut p, &draft, abstract_text);
        p.folder_ids = self.view.selected_folder.iter().cloned().collect();
        p.added_at = now;
        p.updated_at = now;
        normalize_paper(&mut p);
        self.persist_manual_entry(p, fx);
    }

    /// 手动新建与旧版一致按已知文献身份补缺。
    fn persist_manual_entry(&mut self, mut p: PaperSnapshot, fx: &mut DispatchEffects) {
        let index = litboard_core::DedupeIndex::build(&self.workspace_ref().papers);
        let merged = if let Some(pos) = index.find_match(&p) {
            let mut existing = self.workspace_ref().papers[pos].clone();
            if existing.citations.is_none() && p.citations.is_some() {
                existing.citation_source.clone_from(&p.citation_source);
            }
            litboard_core::merge_import_into_base(&mut existing, &p);
            existing.updated_at = now_millis();
            p = existing;
            true
        } else { false };
        if !self.persist_paper_action(p, fx) { return; }
        self.view.add_draft = AddPaperDraft::default();
        self.view.integrations.enrich.add_abstract.clear();
        fx.toast = Some(if merged { "与已有文献重复，已合并元数据" } else { "已添加新文献" }.into());
    }

    /// 手工设置阅读状态并重置该篇计时。
    pub(crate) fn handle_set_status(&mut self, pid: &PaperId, status: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        self.pdf_reading.clear_paper(pid);
        p.status = status;
        p.updated_at = now_millis();
        normalize_paper(&mut p);
        if !self.persist_paper_action(p, fx) { return; }
        fx.toast = Some("阅读状态已更新".into());
    }

    /// 更新指定文献的 0–5 星级评分。
    pub(crate) fn handle_set_rating(&mut self, pid: &PaperId, rating: u8, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        p.rating = i64::from(rating.min(5));
        p.updated_at = now_millis();
        if !self.persist_paper_action(p, fx) { return; }
        fx.toast = Some(format!("已设为 {rating} 星"));
    }

    /// 切换文献所属文件夹归属并落盘。
    pub(crate) fn handle_toggle_folder(&mut self, pid: &PaperId, folder_id: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        if let Some(pos) = p.folder_ids.iter().position(|f| f == &folder_id) { p.folder_ids.remove(pos); } else { p.folder_ids.push(folder_id); }
        p.updated_at = now_millis();
        if !self.persist_paper_action(p, fx) { return; }
        fx.toast = Some("文件夹归属已更新".into());
    }

    /// 拖拽文献到文件夹（幂等加入目标目录并落盘）。
    pub(crate) fn handle_assign_folder(&mut self, pid: &PaperId, folder_id: String, fx: &mut DispatchEffects) {
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        if !p.folder_ids.iter().any(|f| f == &folder_id) {
            p.folder_ids.push(folder_id); p.updated_at = now_millis();
            if !self.persist_paper_action(p, fx) { return; }
            fx.toast = Some("已拖入目标文件夹".into());
        }
    }

    /// 新建并保存文件夹。
    pub(crate) fn handle_create_folder(&mut self, name: String, parent_id: String, fx: &mut DispatchEffects) {
        let folder = match self.build_folder(&name, &parent_id) {
            Ok(folder) => folder,
            Err(error) => { fx.toast = Some(error.into()); return; }
        };
        let name = folder.name.clone();
        if let Some(svc) = &mut self.library {
            svc.upsert_folder(folder);
            if !self.persist_action(fx) { return; }
        } else {
            self.push_memory_undo(); self.memory_ws.folders.push(folder);
            self.memory_ws = normalize_workspace(self.memory_ws.clone()); self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some(format!("已创建文件夹「{name}」"));
    }

    /// 验证名称和父级并构建新目录。
    fn build_folder(&mut self, name: &str, parent_id: &str) -> Result<FolderSnapshot, &'static str> {
        let trimmed: String = name.trim().chars().take(80).collect();
        let folders = &self.workspace_ref().folders;
        if trimmed.is_empty() || crate::folder_ops::folder_name_exists(folders, parent_id, &trimmed, None) {
            return Err("文件夹名称为空或该位置已存在同名文件夹");
        }
        if !parent_id.is_empty() && !folders.iter().any(|f| f.id == parent_id && f.deleted_at.is_none()) {
            return Err("父文件夹已不存在");
        }
        let now = now_millis();
        Ok(FolderSnapshot {
            id: format!("f_{now}_{}", self.next_seq()), name: trimmed, parent_id: parent_id.into(),
            sort_index: self.workspace_ref().folders.len() as i64, updated_at: now, deleted_at: None,
        })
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
            if !self.persist_action(fx) { return; }
        } else {
            self.push_memory_undo();
            self.memory_ws.notes.push(note);
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        fx.toast = Some("已保存关联笔记".into());
    }

    /// 仅将活跃文献移入回收站。
    pub(crate) fn handle_soft_delete(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        if !self.workspace_ref().papers.iter().any(|p| &p.id == id && p.deleted_at.is_none()) {
            fx.toast = Some("文献不存在或已经删除".into());
            return;
        }
        self.record_command("library:delete-paper", id.as_str());
        let now = now_millis();
        if let Some(svc) = &mut self.library {
            match svc.soft_delete_papers_committed(&[id.as_str()], now) {
                Ok(0) => { fx.toast = Some("文献不存在".into()); return; }
                Ok(_) => {
                    let (undo, redo) = svc.history_flags();
                    self.sync_undo_flags(undo, redo);
                }
                Err(err) => {
                    let msg = self.report_library_error("移入回收站", err);
                    fx.toast = Some(msg);
                    self.rebuild_projection();
                    return;
                }
            }
        } else {
            self.soft_delete_memory_paper(id, now);
        }
        self.rebuild_projection();
        fx.toast = Some(format!("已移入回收站：{}", id.as_str()));
    }

    /// 内存模式下标记单篇文献进入回收站。
    fn soft_delete_memory_paper(&mut self, id: &PaperId, now: i64) {
        self.push_memory_undo();
        if let Some(p) = self.memory_ws.papers.iter_mut().find(|p| &p.id == id) {
            p.deleted_at = Some(now);
            p.updated_at = now;
        }
        self.mark_memory_dirty();
    }

    /// 仅恢复仍在保留期内的文献。
    pub(crate) fn handle_restore_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        let now = now_millis();
        let Some(mut p) = self.find_paper_clone(id).filter(|p| crate::folder_ops::trash::in_trash(p, now)) else { return };
        p.deleted_at = None;
        p.updated_at = now;
        if !self.persist_paper_action(p, fx) { return; }
        fx.toast = Some("已从回收站恢复文献".into());
    }

    /// 永久删除使用保留记录的墓碑事务。
    pub(crate) fn handle_purge_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        self.purge_trash_targets(std::slice::from_ref(id), fx);
    }

    /// 离线一键补全当前库中缺失的引用键与默认字段。
    pub(crate) fn handle_quick_enrich(&mut self, fx: &mut DispatchEffects) {
        let mut updated_count = 0;
        self.with_history_group("quick_enrich", |app| updated_count = app.enrich_missing_fields_offline());
        if self.has_unsaved_library_changes() { fx.toast = self.view.status_banner.clone(); return; }
        self.rebuild_projection();
        fx.toast = Some(format!("元数据规范化补全完成（更新 {updated_count} 篇）"));
    }

    /// 载入示例文献，已有库中仅追加或补缺。
    pub(crate) fn handle_load_demo(&mut self, fx: &mut DispatchEffects) {
        let demo = build_synthetic_workspace(36);
        let ws = self.workspace_ref();
        if !ws.papers.is_empty() || !ws.notes.is_empty() || !ws.folders.is_empty()
            || !ws.saved_searches.is_empty() || !ws.tag_color_records.is_empty() || !ws.tag_colors.is_empty() {
            self.append_demo(demo.papers, fx);
            return;
        }
        if !self.persist_action(fx) { return; }
        if let Some(svc) = &mut self.library {
            if let Err(e) = svc.replace_all(demo) { fx.toast = Some(self.report_library_error("载入示例", e)); return; }
            self.sync_undo_flags(false, false);
        } else { self.memory_ws = demo; }
        self.rebuild_projection();
        fx.toast = Some("已载入 36 篇学术示例文献".into());
    }

    /// 在已使用的文献库中保留原目录、笔记和文献，按导入身份追加示例。
    fn append_demo(&mut self, mut papers: Vec<PaperSnapshot>, fx: &mut DispatchEffects) {
        for p in &mut papers { p.folder_ids.clear(); }
        let mut next = self.workspace_ref().clone();
        let stats = litboard_import::add_papers_deduped(&mut next, papers);
        let before: std::collections::HashMap<_, _> = self.workspace_ref().papers.iter()
            .map(|p| (p.id.clone(), p)).collect();
        let changed: Vec<_> = next.papers.into_iter()
            .filter(|p| before.get(&p.id).copied() != Some(p)).collect();
        self.with_history_group("append_demo", |app| {
            for p in changed { app.upsert_paper_quiet(p); }
            if !app.commit_governance(fx) { return; }
            fx.toast = Some(format!("已载入 {} 篇示例，匹配 {} 篇", stats.added, stats.merged));
        });
    }
}
