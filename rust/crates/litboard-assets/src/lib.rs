//! LitBoard 受管资产、目录搬移、快照备份与恢复。

#![forbid(unsafe_code)]

pub mod backup;
mod backup_io;
pub mod paths;

pub use backup::{
    SnapshotAssetEntry, SnapshotDbMeta, SnapshotManifest, create_snapshot, list_snapshots,
    restore_snapshot, sha256_file, verify_snapshot,
};
pub use paths::{
    MANAGED_CONFIG_DIRS, is_managed_config_path, move_managed_dirs, rebase_managed_path,
    rebase_workspace_paths,
};

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_db::LibraryDb;
    use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn backup_verify_restore_and_move_managed_dirs_work() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
        let root = std::env::temp_dir().join(format!("litboard-assets-{stamp}"));
        let cfg = root.join("cfg");
        let lib_dir = root.join("lib");
        let bak_dir = root.join("backup");
        fs::create_dir_all(cfg.join("attachments")).expect("mkdir");
        let pdf = cfg.join("attachments").join("demo.pdf");
        fs::write(&pdf, b"%PDF-1.4 demo").expect("pdf");

        let mut db = LibraryDb::open(&lib_dir).expect("open");
        let paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
            "id": "p_bak_1", "title": "Backup Test",
            "attachments": [{"id": "att_1", "kind": "pdf", "fileName": "demo.pdf", "path": pdf.to_string_lossy(), "addedAt": 1000}]
        })).expect("paper");
        db.replace_state(WorkspaceSnapshot {
            papers: vec![paper], notes: vec![], folders: vec![], saved_searches: vec![],
            tag_colors: BTreeMap::new(), tag_color_records: vec![],
        }).expect("replace");

        let manifest = create_snapshot(&db, &bak_dir, 3).expect("snapshot");
        assert_eq!(manifest.assets.len(), 1);
        assert_eq!(list_snapshots(&bak_dir).expect("list").len(), 1);
        verify_snapshot(&bak_dir, &manifest.snapshot_id).expect("verify");

        let restored_lib = root.join("restored-lib");
        let restored_cfg = root.join("restored-cfg");
        restore_snapshot(&bak_dir, &manifest.snapshot_id, &restored_lib, &restored_cfg).expect("restore");
        let reopened = LibraryDb::open(&restored_lib).expect("reopen");
        assert_eq!(reopened.load_state().expect("load").papers[0].title, "Backup Test");
        assert!(restored_cfg.join("restored-assets").join(&manifest.snapshot_id).join("demo.pdf").exists());

        let moved_cfg = root.join("moved-cfg");
        let mut ws = db.load_state().expect("ws");
        let moved = move_managed_dirs(&cfg, &moved_cfg).expect("move");
        assert_eq!(moved.len(), 1);
        assert!(rebase_workspace_paths(&mut ws, &cfg, &moved_cfg) >= 1);
        drop(reopened);
        drop(db);
        let _ = fs::remove_dir_all(&root);
    }
}
