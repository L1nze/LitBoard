//! 自动归并的 SQLite 全文迁移、冲突和回滚。

use litboard_core::WorkspaceSignatures;
use litboard_db::LibraryDb;
use litboard_model::{PaperSnapshot, normalize_paper};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const SOURCE: &str = "p_imp_1";
const TARGET: &str = "target";
const SOURCE_ATT: &str = "att_source";
const TARGET_ATT: &str = "att_target";

struct Fixture {
    root: PathBuf,
    db: LibraryDb,
    raw: Connection,
    source: PaperSnapshot,
    target: PaperSnapshot,
    merged: PaperSnapshot,
    base: WorkspaceSignatures,
}

impl Fixture {
    /// 建立含来源、目标题录和全文索引的临时库。
    fn new() -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("lb-db-fresh-pdf-{stamp}-{}", std::process::id()));
        let mut db = LibraryDb::open(&root).unwrap();
        let source = paper(SOURCE, SOURCE_ATT, "", &"a".repeat(64));
        let target = paper(TARGET, TARGET_ATT, "10.1234/test", &"b".repeat(64));
        let ws = serde_json::from_value(json!({"papers":[source, target]})).unwrap();
        db.replace_state(ws).unwrap();
        let (ws, base) = db.load_state_with_signatures().unwrap();
        let source = ws.papers.iter().find(|p| p.id.as_str() == SOURCE).unwrap().clone();
        let target = ws.papers.iter().find(|p| p.id.as_str() == TARGET).unwrap().clone();
        let mut merged = target.clone();
        litboard_core::merge_import_into_base(&mut merged, &source);
        merged.updated_at = 2;
        normalize_paper(&mut merged);
        let raw = Connection::open(db.path()).unwrap();
        index(&raw, SOURCE, SOURCE_ATT, "freshneedle", &"a".repeat(64));
        index(&raw, TARGET, TARGET_ATT, "retainedneedle", &"b".repeat(64));
        Self { root, db, raw, source, target, merged, base }
    }

    /// 以夹具中的基线和候选题录执行数据库归并。
    fn merge(&mut self) -> Result<WorkspaceSignatures, litboard_db::DbError> {
        self.db.merge_fresh_pdf(&self.source, &self.target, &self.merged, &self.base)
    }

    /// 关闭归并测试库连接并删除临时目录。
    fn cleanup(self) {
        drop((self.db, self.raw));
        fs::remove_dir_all(self.root).unwrap();
    }
}

/// 构造含指定DOI和单个PDF的合成题录。
fn paper(id: &str, aid: &str, doi: &str, fp: &str) -> PaperSnapshot {
    serde_json::from_value(json!({"id":id,"title":"Article","doi":doi,"addedAt":1,"updatedAt":1,
        "attachments":[{"id":aid,"kind":"pdf","fileName":format!("{aid}.pdf"),
        "path":format!("C:/synthetic/{aid}.pdf"),"fingerprint":fp,"addedAt":1}]})).unwrap()
}

/// 为指定附件插入正文页及全文检索记录。
fn index(conn: &Connection, pid: &str, aid: &str, text: &str, fp: &str) {
    conn.execute("INSERT INTO pdf_text(paper_id,attachment_id,fingerprint,method,pages,updated_at)
        VALUES(?1,?2,?3,'extract',?4,1)", params![pid, aid, fp, json!([text]).to_string()]).unwrap();
    conn.execute("INSERT INTO pdf_fts(paper_id,attachment_id,page,text) VALUES(?1,?2,0,?3)",
        params![pid, aid, text]).unwrap();
}

/// 通过全文检索查询命中记录的文献及附件归属。
fn index_owner(conn: &Connection, needle: &str) -> (String, String) {
    conn.query_row("SELECT paper_id,attachment_id FROM pdf_fts WHERE pdf_fts MATCH ?1", [needle],
        |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
}

/// 断言全文命中归属及正文页内容正确。
fn assert_index_owner(conn: &Connection, needle: &str, pid: &str, aid: &str) {
    assert_eq!(index_owner(conn, needle), (pid.into(), aid.into()));
    let pages: String = conn.query_row("SELECT CAST(pages AS TEXT) FROM pdf_text WHERE paper_id=?1 AND attachment_id=?2",
        params![pid, aid], |row| row.get(0)).unwrap();
    assert_eq!(pages, json!([needle]).to_string());
}

/// 断言失败归并保留原有两篇题录及各自索引。
fn assert_original(fixture: &Fixture) {
    let ws = fixture.db.load_state().unwrap();
    assert_eq!(ws.papers.len(), 2);
    assert!(ws.papers.contains(&fixture.source));
    assert!(ws.papers.contains(&fixture.target));
    assert_index_owner(&fixture.raw, "freshneedle", SOURCE, SOURCE_ATT);
    assert_index_owner(&fixture.raw, "retainedneedle", TARGET, TARGET_ATT);
}

/// 验证全文索引随归并原子迁移且重启后归属正确。
#[test]
fn fresh_pdf_index_is_moved_atomically_and_reopens_under_target() {
    let mut fixture = Fixture::new();
    fixture.db.set_setting("readpos:target:att_target", &json!(3)).unwrap();
    let signatures = fixture.merge().unwrap();
    assert!(!signatures.papers.contains_key(SOURCE));
    let ws = fixture.db.load_state().unwrap();
    assert_eq!(ws.papers, [fixture.merged.clone()]);
    assert_index_owner(&fixture.raw, "freshneedle", TARGET, SOURCE_ATT);
    assert_index_owner(&fixture.raw, "retainedneedle", TARGET, TARGET_ATT);
    let reopened = LibraryDb::open(&fixture.root).unwrap();
    assert_eq!(reopened.load_state().unwrap().papers, ws.papers);
    assert_eq!(reopened.get_setting("readpos:target:att_target").unwrap(), Some(json!(3)));
    let reader = Connection::open(reopened.path()).unwrap();
    assert_index_owner(&reader, "freshneedle", TARGET, SOURCE_ATT);
    let source_rows: i64 = reader.query_row("SELECT COUNT(*) FROM pdf_text WHERE paper_id=?1", [SOURCE], |r| r.get(0)).unwrap();
    assert_eq!(source_rows, 0);
    drop((reopened, reader));
    fixture.cleanup();
}

/// 验证目标写入失败时来源删除及全文迁移回滚。
#[test]
fn failed_target_write_rolls_back_source_delete_and_fulltext_move() {
    let mut fixture = Fixture::new();
    fixture.raw.execute_batch("CREATE TRIGGER fail_merge BEFORE UPDATE ON papers WHEN OLD.id='target'
        BEGIN SELECT RAISE(ABORT,'injected merge failure'); END").unwrap();
    let error = fixture.merge().unwrap_err().to_string();
    assert!(error.contains("injected merge failure"), "{error}");
    assert_original(&fixture);
    let reopened = LibraryDb::open(&fixture.root).unwrap();
    assert_eq!(reopened.load_state().unwrap().papers.len(), 2);
    drop(reopened);
    fixture.cleanup();
}

/// 验证目标索引冲突或来源附件变化阻止归并。
#[test]
fn target_index_conflict_and_source_attachment_change_are_rejected() {
    let mut fixture = Fixture::new();
    index(&fixture.raw, TARGET, SOURCE_ATT, "collisionneedle", &"a".repeat(64));
    assert!(fixture.merge().unwrap_err().to_string().contains("全文索引"));
    assert_original(&fixture);
    fixture.raw.execute("DELETE FROM pdf_text WHERE paper_id=?1 AND attachment_id=?2", params![TARGET, SOURCE_ATT]).unwrap();
    fixture.raw.execute("DELETE FROM pdf_fts WHERE paper_id=?1 AND attachment_id=?2", params![TARGET, SOURCE_ATT]).unwrap();
    fixture.raw.execute("UPDATE attachments SET path='C:/synthetic/replaced.pdf' WHERE paper_id=?1", [SOURCE]).unwrap();
    assert!(fixture.merge().unwrap_err().to_string().contains("附件"));
    assert_original(&fixture);
    fixture.cleanup();
}
