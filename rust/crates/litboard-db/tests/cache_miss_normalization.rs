//! 缓存失效后全库归一化一致性与严格增量事务回滚测试。

#![forbid(unsafe_code)]

use litboard_db::{DbError, LibraryDb, WorkspaceDelta};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct IsoDir(PathBuf);

impl IsoDir {
    /// 创建当前测试专用的隔离临时目录。
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("litboard-db-norm-{tag}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("mkdir");
        Self(path)
    }
}

impl Drop for IsoDir {
    /// 删除测试结束后的临时目录。
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 写入外部全文索引以推进跨连接数据版本。
fn bump_pdf_text_version(db: &LibraryDb, paper_id: &str, att_id: &str) {
    let ext = Connection::open(db.path()).expect("open ext");
    ext.execute(
        "INSERT OR REPLACE INTO pdf_text(paper_id, attachment_id, fingerprint, updated_at)
         VALUES(?1, ?2, 'fp1', 999)",
        params![paper_id, att_id],
    ).expect("insert pdf_text");
}

/// 构造含悬空目录引用且缺少笔记投影的旧式文献行。
fn seed_drifted_paper_and_note(db: &mut LibraryDb) {
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({
        "papers": [{
            "id": "p1", "key": "k1", "title": "Paper One", "status": "unread",
            "attachments": [{"id": "att1", "kind": "pdf", "path": "a.pdf"}],
            "addedAt": 1000, "updatedAt": 1000
        }],
        "notes": [{
            "id": "n1", "paperId": "p1", "title": "Note", "content": "Projected body",
            "createdAt": 1000, "updatedAt": 1000
        }]
    })).expect("ws");
    db.replace_state(ws).expect("seed");
    let raw = Connection::open(db.path()).expect("raw");
    raw.execute(
        "UPDATE papers SET data = json_set(data, '$.folderIds', json('[\"ghost_folder\"]'), '$.notes', '') WHERE id = 'p1'",
        [],
    ).expect("drift row");
}

/// 外部写入 pdf_text 后，阅读状态、增量保存和删除均按全库归一化命中基线。
#[test]
fn cache_miss_after_pdf_text_bump_keeps_normalized_signatures() {
    let dir = IsoDir::new("pdf-text-bump");
    let mut db = LibraryDb::open(&dir.0).expect("open");
    seed_drifted_paper_and_note(&mut db);
    let (ws, mut base) = db.load_state_with_signatures().expect("load");
    let paper = ws.papers[0].clone();
    assert_eq!(paper.notes, "Projected body");
    assert!(paper.folder_ids.is_empty());

    bump_pdf_text_version(&db, "p1", "att1");
    let (reading, rcpt) = db.mark_pdf_reading(&paper, "att1", 2000).expect("mark").expect("updated");
    base.papers.extend(rcpt.signatures.papers);
    assert_eq!(reading.status, "reading");

    bump_pdf_text_version(&db, "p1", "att2");
    let mut edited = reading.clone();
    edited.title = "Updated Title".into();
    let save = db.save_delta_strict(&WorkspaceDelta { papers: vec![edited], ..Default::default() }, &base).expect("save");
    base.papers.extend(save.signatures.papers);

    bump_pdf_text_version(&db, "p1", "att3");
    let del = WorkspaceDelta { removed: vec![("papers", "p1".into()), ("notes", "n1".into())], ..Default::default() };
    let rm = db.save_delta_strict(&del, &base).expect("remove");
    assert_eq!(rm.removed.len(), 2);
}

/// 严格增量写入遇到部分冲突时整批回滚，不产生半提交。
#[test]
fn save_delta_strict_rolls_back_all_entities_on_partial_conflict() {
    let dir = IsoDir::new("strict-rollback");
    let (mut db_a, mut db_b) = (LibraryDb::open(&dir.0).expect("a"), LibraryDb::open(&dir.0).expect("b"));
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({
        "papers": [
            {"id": "p1", "key": "k1", "title": "One", "updatedAt": 100},
            {"id": "p2", "key": "k2", "title": "Two", "updatedAt": 100}
        ]
    })).expect("ws");
    let base = db_a.replace_state(ws).expect("seed");
    let (ws_a, _) = db_a.load_state_with_signatures().expect("load a");

    let mut p2_b: PaperSnapshot = ws_a.papers[1].clone();
    p2_b.title = "Remote Two".into();
    db_b.save_delta(&WorkspaceDelta { papers: vec![p2_b], ..Default::default() }, Some(&base)).expect("save b");

    let (mut p1_a, mut p2_a) = (ws_a.papers[0].clone(), ws_a.papers[1].clone());
    p1_a.title = "Should Roll Back".into();
    p2_a.title = "Conflicting Two".into();
    let err = db_a.save_delta_strict(&WorkspaceDelta { papers: vec![p1_a, p2_a], ..Default::default() }, &base).unwrap_err();
    assert!(matches!(err, DbError::Conflict(_)));

    let disk = db_a.load_state().expect("reload");
    assert_eq!(disk.papers.iter().find(|p| p.id.as_str() == "p1").unwrap().title, "One");
    assert_eq!(disk.papers.iter().find(|p| p.id.as_str() == "p2").unwrap().title, "Remote Two");
}
