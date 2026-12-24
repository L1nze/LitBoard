//! 旧附件标识收敛后清理对应副本索引。
use super::*;

/// 验证附件收敛清理旧非空标识索引并保留空标识索引。
#[test]
fn core_convergence_cleans_removed_legacy_nonempty_id_but_keeps_empty_id() {
    let dir = TempLibrary::new();
    let mut db = LibraryDb::open(&dir.0).unwrap();
    let mut ws: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    let mut original = paper("p1");
    original.attachments[4].id = litboard_types::AttachmentId::new("old invalid id").unwrap();
    ws.papers.push(original);
    let base = db.replace_state(ws).unwrap();
    let raw = Connection::open(db.path()).unwrap();
    for id in ["main", "copy", "alias", "retained", "old invalid id", ""] {
        seed_index(&raw, "p1", id);
    }
    let mut merged = db.load_state().unwrap().papers.remove(0);
    dedupe_import_attachments(&mut merged);
    assert_eq!(merged.attachments.len(), 2);
    assert_ne!(merged.attachments[1].id.as_str(), "old invalid id");
    save_paper(&mut db, merged, &base);
    for id in ["copy", "alias", "retained", "old invalid id"] {
        assert_index(&raw, "p1", id, false);
    }
    assert_index(&raw, "p1", "main", true);
    assert_index(&raw, "p1", "", true);
}
