//! 实体级增量替换写回、零误写与正文索引清理回归测试。

use crate::LibraryDb;
use litboard_model::{WorkspaceSnapshot, normalize_workspace};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// 生成带作者、标签与附件的合成文献。
fn paper(id: &str, title: &str, folder: &str, path: &Path, fp: &str, read_at: Option<i64>) -> Value {
    json!({
        "id": id, "title": title, "authors": ["Alice", "Bob"],
        "tags": ["ml", "nlp"], "folderIds": [folder],
        "updatedAt": 1000, "lastReadAt": read_at,
        "attachments": [{"id": format!("att_{id}"), "kind": "pdf", "path": path, "fingerprint": fp}]
    })
}

/// 构造包含多篇文献与全类实体的初始工作区。
fn seed_workspace(pdf: &Path, fp: &str) -> WorkspaceSnapshot {
    normalize_workspace(serde_json::from_value(json!({
        "papers": [
            paper("p_keep_1", "Keep One", "f_keep", pdf, fp, Some(100)),
            paper("p_keep_2", "Keep Two", "f_keep", pdf, fp, Some(100)),
            paper("p_read", "Read Stamp", "f_keep", pdf, fp, Some(100)),
            paper("p_mod", "Before Mod", "f_keep", pdf, fp, Some(100)),
            paper("p_del", "To Remove", "f_del", pdf, fp, Some(100))
        ],
        "notes": [
            {"id": "n_keep", "paperId": "p_keep_1", "title": "Stay", "createdAt": 1000, "updatedAt": 1000},
            {"id": "n_del", "paperId": "p_keep_2", "title": "Drop", "createdAt": 1000, "updatedAt": 1000}
        ],
        "folders": [
            {"id": "f_keep", "name": "Keep", "updatedAt": 1000},
            {"id": "f_del", "name": "Drop", "updatedAt": 1000}
        ],
        "savedSearches": [
            {"id": "s_keep", "name": "Stay", "query": "ml", "updatedAt": 1000},
            {"id": "s_del", "name": "Drop", "query": "old", "updatedAt": 1000}
        ],
        "tagColorRecords": [
            {"tag": "ml", "color": "#111111", "updatedAt": 1000},
            {"tag": "old", "color": "#222222", "updatedAt": 1000}
        ]
    })).unwrap())
}

/// 构造含新增、修改、删除及仅阅读时间变化的目标快照。
fn next_workspace(pdf: &Path, fp: &str) -> WorkspaceSnapshot {
    normalize_workspace(serde_json::from_value(json!({
        "papers": [
            paper("p_keep_1", "Keep One", "f_keep", pdf, fp, Some(100)),
            paper("p_keep_2", "Keep Two", "f_keep", pdf, fp, Some(100)),
            paper("p_read", "Read Stamp", "f_keep", pdf, fp, Some(999)),
            paper("p_mod", "After Mod", "f_keep", pdf, fp, Some(100)),
            paper("p_add", "Added Paper", "f_add", pdf, fp, None)
        ],
        "notes": [
            {"id": "n_keep", "paperId": "p_keep_1", "title": "Stay", "createdAt": 1000, "updatedAt": 1000},
            {"id": "n_add", "paperId": "p_add", "title": "New", "createdAt": 2000, "updatedAt": 2000}
        ],
        "folders": [
            {"id": "f_keep", "name": "Keep", "updatedAt": 1000},
            {"id": "f_add", "name": "New Folder", "updatedAt": 2000}
        ],
        "savedSearches": [
            {"id": "s_keep", "name": "Stay", "query": "ml", "updatedAt": 1000},
            {"id": "s_add", "name": "New", "query": "nlp", "updatedAt": 2000}
        ],
        "tagColorRecords": [
            {"tag": "ml", "color": "#111111", "updatedAt": 1000},
            {"tag": "nlp", "color": "#333333", "updatedAt": 2000}
        ]
    })).unwrap())
}

/// 创建临时目录及可核实 PDF 文件。
fn temp_fixture() -> (PathBuf, PathBuf, String) {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("lb-diff-{stamp}-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let pdf = root.join("sample.pdf");
    fs::write(&pdf, b"%PDF-1.4 synthetic").unwrap();
    (root, pdf, "b".repeat(64))
}

/// 写入正文及全文索引并安装未变行写入阻断触发器。
fn install_guards_and_indexes(conn: &Connection, fp: &str) {
    for id in ["p_keep_1", "p_del"] {
        let att = format!("att_{id}");
        conn.execute("INSERT INTO pdf_text(paper_id, attachment_id, fingerprint) VALUES(?1,?2,?3)", params![id, att, fp]).unwrap();
        conn.execute("INSERT INTO pdf_fts(paper_id, attachment_id, page, text) VALUES(?1,?2,0,'body')", params![id, att]).unwrap();
    }
    conn.execute_batch(
        "CREATE TRIGGER guard_paper_upd BEFORE UPDATE ON papers WHEN OLD.id IN ('p_keep_1','p_keep_2')
         BEGIN SELECT RAISE(ABORT,'unchanged paper updated'); END;
         CREATE TRIGGER guard_paper_del BEFORE DELETE ON papers WHEN OLD.id IN ('p_keep_1','p_keep_2')
         BEGIN SELECT RAISE(ABORT,'unchanged paper deleted'); END;
         CREATE TRIGGER guard_authors_del BEFORE DELETE ON authors WHEN OLD.paper_id IN ('p_keep_1','p_keep_2')
         BEGIN SELECT RAISE(ABORT,'unchanged authors deleted'); END;
         CREATE TRIGGER guard_note_upd BEFORE UPDATE ON notes WHEN OLD.id = 'n_keep'
         BEGIN SELECT RAISE(ABORT,'unchanged note updated'); END;
         CREATE TRIGGER guard_folder_upd BEFORE UPDATE ON folders WHEN OLD.id = 'f_keep'
         BEGIN SELECT RAISE(ABORT,'unchanged folder updated'); END;",
    ).unwrap();
}

/// 核对增量替换跳过未变实体、正确落盘变更并清理索引。
#[test]
fn replace_state_checked_writes_only_changed_entities() {
    let (root, pdf, fp) = temp_fixture();
    let mut db = LibraryDb::open(&root).unwrap();
    let initial = seed_workspace(&pdf, &fp);
    db.replace_state(initial).unwrap();
    install_guards_and_indexes(&db.conn, &fp);
    let (_, base) = db.load_state_with_signatures().unwrap();
    let version = db.data_version().unwrap();
    let target = next_workspace(&pdf, &fp);
    let before_changes = db.conn.total_changes();
    db.replace_state_checked(target.clone(), &base, version, |p, h| p == pdf && h == fp).unwrap();
    let diff_changes = db.conn.total_changes() - before_changes;
    assert_eq!(db.load_state().unwrap(), target);
    assert_counts(&db.conn, diff_changes, &root, &pdf, &fp);
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

/// 核对索引清理、子表结果及增量变更量显著小于全量重写。
fn assert_counts(conn: &Connection, diff_changes: u64, root: &Path, pdf: &Path, fp: &str) {
    let idx: i64 = conn.query_row("SELECT count(*) FROM pdf_text", [], |r| r.get(0)).unwrap();
    let fts: i64 = conn.query_row("SELECT count(*) FROM pdf_fts", [], |r| r.get(0)).unwrap();
    let dangling: i64 = conn.query_row("SELECT count(*) FROM folder_items WHERE folder_id='f_del'", [], |r| r.get(0)).unwrap();
    assert_eq!((idx, fts, dangling), (1, 1, 0));
    let full_dir = root.join("full");
    let mut full_db = LibraryDb::open(&full_dir).unwrap();
    full_db.replace_state(seed_workspace(pdf, fp)).unwrap();
    let before_full = full_db.conn.total_changes();
    full_db.replace_state(next_workspace(pdf, fp)).unwrap();
    let full_changes = full_db.conn.total_changes() - before_full;
    assert!(diff_changes < full_changes, "diff={diff_changes} should be < full={full_changes}");
}
