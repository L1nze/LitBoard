//! 回放文献快照归属时同步其全文索引，保留受管原件。
use crate::state::{AppState, DispatchEffects};
use litboard_model::AttachmentSnapshot;
use litboard_search::FulltextEntry;
use std::collections::HashMap;
use std::path::Path;

type Snapshots = HashMap<(String, String), AttachmentSnapshot>;

impl AppState {
    /// 只跟踪网页附件的精确归属和指纹。
    pub(super) fn snapshot_identities(&self) -> Snapshots {
        let config = &self.settings_rt.config_dir;
        self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).flat_map(|p| {
            let root = litboard_agent::file_tools::summary::managed_summary_dir(p.id.as_str()).ok()
                .map(|dir| config.join(dir));
            p.attachments.iter().filter(move |a| {
                a.kind == "snapshot" && !a.fingerprint.is_empty() && root.as_ref().is_some_and(|dir| {
                    Path::new(&a.path) == dir.join(format!("{}.snapshot", a.id))
                })
            }).map(|a| ((p.id.to_string(), a.id.to_string()), a.clone()))
        }).collect()
    }

    /// 仅在历史成功提交后刷新增减的快照索引。
    pub(super) fn sync_snapshot_history(&mut self, before: Snapshots, fx: &mut DispatchEffects) {
        let after = self.snapshot_identities();
        if before == after { return; }
        self.ensure_fulltext_loaded();
        let Some(store) = &self.fulltext else { return };
        for (key, att) in &before {
            if after.contains_key(key) { continue; }
            let result = store.with_store(|s| {
                if s.entry_meta(&key.0, &key.1)?.is_some_and(|m| m.method == "snapshot" && m.fingerprint == att.fingerprint) {
                    s.invalidate(&key.0, Some(&key.1))?;
                }
                Ok::<_, litboard_search::SearchError>(())
            });
            if let Err(err) = result { fx.toast = Some(format!("快照索引移除失败：{err}")); }
        }
        for (key, att) in after {
            if before.contains_key(&key) { continue; }
            let result = restore_entry(&key, &att).and_then(|entry| {
                store.with_store(|s| {
                    if s.entry_meta(&key.0, &key.1).map_err(|e| e.to_string())?.is_some() {
                        return Err("快照索引已被其他操作占用".into());
                    }
                    s.put(&entry).map_err(|err| err.to_string())
                })
            });
            if let Err(err) = result { fx.toast = Some(format!("快照索引恢复失败：{err}")); }
        }
    }
}

/// 只从与原指纹一致的受管正文恢复索引。
fn restore_entry(key: &(String, String), att: &AttachmentSnapshot) -> Result<FulltextEntry, String> {
    let path = Path::new(&att.path).join("page.md");
    let body = crate::attachment_ops::snapshot_preview::read_snapshot(&path)?;
    if crate::pdf_direct_import::sha256_hex(body.as_bytes()) != att.fingerprint {
        return Err("快照正文已被修改".into());
    }
    let mut chars = body.chars();
    let mut pages = Vec::new();
    while !chars.as_str().is_empty() { pages.push(chars.by_ref().take(200_000).collect()); }
    Ok(FulltextEntry { paper_id: key.0.clone(), attachment_id: key.1.clone(), method: "snapshot".into(),
        fingerprint: att.fingerprint.clone(), pages, updated_at: crate::actions_library::now_millis() })
}
