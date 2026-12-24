//! 文献行本地附件导入，提交后写入全文索引。

#[path = "pdf_attachment_directory.rs"]
mod directory;

use crate::actions_library::now_millis;
use crate::pdf_direct_import::{
    apply_auto_rename_if_enabled, build_attachment_snap, copy_into_managed_item_dir,
    index_attachment_if_missing, insert_attachment_ordered, is_managed_copy,
    repair_managed_attachment, same_selected_path, sha256_hex,
};
use crate::state::{AppState, DispatchEffects};
use litboard_model::{AttachmentSnapshot, PaperSnapshot, attachment_kind_for_file, normalize_paper};
use litboard_types::{AttachmentId, PaperId};
use std::fs;
use std::path::Path;

enum AttachmentStage {
    Added(AttachmentSnapshot),
    Repaired(AttachmentSnapshot),
    Existing(AttachmentSnapshot),
}

#[derive(Default)]
struct AttachmentBatch {
    added: usize,
    repaired: usize,
    ids: Vec<AttachmentId>,
    notices: Vec<String>,
}

impl AttachmentBatch {
    /// 记录附件新增、修复、重复或失败并收集索引目标。
    fn record(&mut self, stage: Result<AttachmentStage, String>) {
        let att = match stage {
            Ok(AttachmentStage::Added(att)) => { self.added += 1; att }
            Ok(AttachmentStage::Repaired(att)) => { self.repaired += 1; att }
            Ok(AttachmentStage::Existing(att)) => {
                self.notice("文件已在当前条目附件中".into());
                att
            }
            Err(err) => { self.notice(err); return; }
        };
        if !self.ids.contains(&att.id) { self.ids.push(att.id); }
    }

    /// 追加附件导入提示并避免重复消息。
    fn notice(&mut self, message: String) {
        if !self.notices.contains(&message) { self.notices.push(message); }
    }

    /// 判断本批附件是否有新增或修复。
    fn changed(&self) -> bool { self.added + self.repaired > 0 }

    /// 从文献附件中提取本次待补全文索引的附件。
    fn index_targets(&self, paper: &PaperSnapshot) -> Vec<AttachmentSnapshot> {
        paper.attachments.iter().filter(|att| self.ids.contains(&att.id)).cloned().collect()
    }

    /// 汇总附件新增、修复计数及相关提示。
    fn toast(&self) -> Option<String> {
        let mut successes = Vec::new();
        if self.added > 0 { successes.push(format!("已添加 {} 个附件", self.added)); }
        if self.repaired > 0 { successes.push(format!("已修复 {} 个附件", self.repaired)); }
        if successes.is_empty() {
            return (!self.notices.is_empty()).then(|| self.notices.join("；"));
        }
        let suffix = if self.notices.is_empty() { String::new() } else { format!("（{}）", self.notices.join("；")) };
        Some(format!("{}{suffix}", successes.join("，")))
    }
}

impl AppState {
    /// 将所选文件复制到条目受管目录，成功提交才追加索引。
    pub(crate) fn handle_attach_files(&mut self, pid: &PaperId, paths: &[String], fx: &mut DispatchEffects) {
        if self.has_unsaved_library_changes() && !self.persist_action(fx) { return; }
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid && p.deleted_at.is_none()).cloned() else { return };
        let mut batch = AttachmentBatch::default();
        for raw in paths {
            batch.record(self.stage_single_attachment(&mut paper, Path::new(raw)));
        }
        let now = now_millis();
        if batch.changed() {
            paper.updated_at = now;
            normalize_paper(&mut paper);
        }
        let targets = batch.index_targets(&paper);
        if batch.changed() && !self.persist_paper_action(paper, fx) { return; }
        self.index_row_attachments(pid, &targets, now, &mut batch);
        fx.toast = batch.toast();
        self.rebuild_projection();
    }

    /// 为指定文献附件补建全文索引并汇总错误。
    fn index_row_attachments(&mut self, pid: &PaperId, targets: &[AttachmentSnapshot], now: i64, batch: &mut AttachmentBatch) {
        if targets.is_empty() { return; }
        self.ensure_fulltext_loaded();
        let mut errors = Vec::new();
        for att in targets {
            if let Err(err) = index_attachment_if_missing(self.fulltext.as_ref(), pid.as_str(), att, None, now) {
                errors.push(format!("{}：{err}", att.file_name));
            }
        }
        if !errors.is_empty() {
            batch.notice(format!("全文索引失败 {} 份（{}）", errors.len(), errors.join("；")));
        }
    }

    /// 读取所选文件、检查已有附件并受管收纳。
    fn stage_single_attachment(&mut self, paper: &mut PaperSnapshot, src: &Path) -> Result<AttachmentStage, String> {
        let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("attachment");
        if name.to_ascii_lowercase().ends_with(".lnk") {
            return Err("快捷方式（.lnk）无法作为附件，已跳过".into());
        }
        let meta = directory::safe_metadata(src).map_err(|e| format!("读取源文件失败：{e}"))?;
        if meta.is_dir() { return self.stage_directory_attachment(paper, src, name); }
        let bytes = fs::read(src).map_err(|e| format!("读取源文件失败：{e}"))?;
        let hash = sha256_hex(&bytes);
        let kind = attachment_kind_for_file(name);
        if let Some(stage) = self.repair_row_attachment(paper, src, &bytes, &hash, kind)? {
            return Ok(stage);
        }
        let stored = copy_into_managed_item_dir(&self.settings_rt.config_dir, paper.id.as_str(), src, &bytes, &hash)
            .map_err(|e| format!("复制附件失败：{e}"))?;
        let now = now_millis();
        let att = build_attachment_snap(format!("att_{now}_{}", self.next_seq()), kind.into(), name.to_owned(), stored, &hash, now);
        insert_attachment_ordered(paper, att.clone());
        if self.settings.auto_rename_on_import {
            apply_auto_rename_if_enabled(paper, att.id.as_str(), &self.settings.pdf_rename_template);
        }
        Ok(AttachmentStage::Added(att))
    }

    /// 目录作为快照附件受管复制，同内容复用。
    fn stage_directory_attachment(&mut self, paper: &mut PaperSnapshot, src: &Path, name: &str) -> Result<AttachmentStage, String> {
        let now = now_millis();
        let id = format!("att_{now}_{}", self.next_seq());
        let config = &self.settings_rt.config_dir;
        let (stored, hash) = directory::store_directory(config, paper.id.as_str(), &id, src)
            .map_err(|e| format!("复制目录附件失败：{e}"))?;
        if let Some(att) = paper.attachments.iter_mut().find(|att| att.kind == "snapshot" && att.fingerprint == hash) {
            if directory::managed_directory_matches(config, paper.id.as_str(), Path::new(&att.path), &hash) {
                fs::remove_dir_all(&stored).map_err(|e| format!("清理重复目录附件失败：{e}"))?;
                return Ok(AttachmentStage::Existing(att.clone()));
            }
            att.path = stored.to_string_lossy().into_owned();
            return Ok(AttachmentStage::Repaired(att.clone()));
        }
        let att = build_attachment_snap(id, "snapshot".into(), name.to_owned(), stored, &hash, now);
        insert_attachment_ordered(paper, att.clone());
        Ok(AttachmentStage::Added(att))
    }

    /// 优先同指纹或同源路径，避免读取未选择的外部引用。
    fn repair_row_attachment(&self, paper: &mut PaperSnapshot, src: &Path, bytes: &[u8], hash: &str, kind: &str) -> Result<Option<AttachmentStage>, String> {
        if !matches!(kind, "pdf" | "epub") { return Ok(None); }
        let canonical = fs::canonicalize(src).ok();
        let config = &self.settings_rt.config_dir;
        let matching = |att: &&mut AttachmentSnapshot| {
            if att.kind != kind { return false; }
            let legacy = att.fingerprint.is_empty() && (same_selected_path(&att.path, src, canonical.as_deref())
                || is_managed_copy(config, Path::new(&att.path), bytes));
            att.fingerprint.eq_ignore_ascii_case(hash) || legacy
        };
        let Some(att) = paper.attachments.iter_mut().find(matching) else { return Ok(None); };
        let repaired = repair_managed_attachment(config, paper.id.as_str(), src, bytes, hash, att)?;
        let stage = if repaired { AttachmentStage::Repaired(att.clone()) } else { AttachmentStage::Existing(att.clone()) };
        Ok(Some(stage))
    }
}
