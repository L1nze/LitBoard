//! 文献库本地的 24 小时元数据尝试台账，按条增量落盘。
use std::{collections::HashMap, path::{Path, PathBuf}};
use litboard_model::PaperSnapshot;
use rusqlite::{Connection, params};

const TTL: i64 = 24 * 3600 * 1000;
const FILE: &str = "enrich-attempts.sqlite";

struct Attempt {
    at: i64,
    baseline: String,
}

#[derive(Default)]
pub(super) struct Ledger {
    path: Option<PathBuf>,
    entries: HashMap<String,Attempt>,
    db: Option<Connection>,
}

impl Ledger {
    /// 每批仅打开一次连接，加载并清理过期记录。
    pub(super) fn use_library(&mut self, root: Option<&Path>, now: i64) -> Result<(),String> {
        let path = root.map(|p| p.join(FILE));
        if self.path != path { self.entries.clear(); }
        self.path = path;
        self.db = None;
        self.entries.retain(|_,v| (0..TTL).contains(&now.saturating_sub(v.at)));
        if let Some(path) = &self.path {
            let (db, entries) = open(path,now).map_err(|e| e.to_string())?;
            self.db = Some(db);
            self.entries = entries;
        }
        Ok(())
    }

    /// 只跳过近期处理且内容未变化的条目。
    pub(super) fn recent(&self, paper: &PaperSnapshot, now: i64) -> bool {
        self.entries.get(paper.id.as_str()).is_some_and(|a| (0..TTL).contains(&now.saturating_sub(a.at))
            && a.baseline == litboard_core::entity_sha1_hash(paper))
    }

    /// 记录已处理版本，仅写入当前一行。
    pub(super) fn mark(&mut self, paper: &PaperSnapshot, now: i64) -> Result<(),String> {
        let baseline = litboard_core::entity_sha1_hash(paper);
        if let Some(db) = &self.db {
            write_attempt(db,paper.id.as_str(), now, &baseline)?;
        }
        self.entries.insert(paper.id.as_str().to_owned(), Attempt { at: now, baseline });
        Ok(())
    }

    /// 结束批次释放数据库文件句柄。
    pub(super) fn close(&mut self) { self.db = None; }
}

/// 建表、过期整理和台账加载仅在批次开始执行。
fn open(path: &Path, now: i64) -> rusqlite::Result<(Connection, HashMap<String,Attempt>)> {
    let db = Connection::open(path)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS attempts (id TEXT PRIMARY KEY, at INTEGER NOT NULL, baseline TEXT NOT NULL);")?;
    db.execute("DELETE FROM attempts WHERE at <= ?1 OR at > ?2",params![now-TTL,now])?;
    let entries = {
        let mut stmt = db.prepare("SELECT id, at, baseline FROM attempts")?;
        stmt.query_map([],|row| Ok((row.get(0)?,Attempt { at: row.get(1)?, baseline: row.get(2)? })))?
            .collect::<rusqlite::Result<HashMap<_,_>>>()?
    };
    Ok((db,entries))
}

/// 复用 SQLite 预编译语句更新单条尝试记录。
fn write_attempt(db: &Connection, id: &str, now: i64, baseline: &str) -> Result<(),String> {
    db.prepare_cached("INSERT INTO attempts(id, at, baseline) VALUES (?1,?2,?3) ON CONFLICT(id) DO UPDATE SET at=excluded.at, baseline=excluded.baseline")
        .and_then(|mut stmt| stmt.execute(params![id,now,baseline])).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 千条写入只执行千行修改，重开后逐条可查。
    #[test]
    fn thousand_attempts_write_one_row_each() {
        let root = tempfile::tempdir().unwrap();
        let mut ledger = Ledger::default();
        let now = 2 * TTL;
        ledger.use_library(Some(root.path()),now).unwrap();
        let before = ledger.db.as_ref().unwrap().total_changes();
        for i in 0..1000 {
            let paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id":format!("p{i}")})).unwrap();
            ledger.mark(&paper,now).unwrap();
            assert!(ledger.recent(&paper,now));
        }
        assert_eq!(ledger.db.as_ref().unwrap().total_changes()-before,1000);
        ledger.close();
        ledger.use_library(Some(root.path()),now+1).unwrap();
        assert_eq!(ledger.entries.len(),1000);
        ledger.close();
        ledger.use_library(Some(root.path()),now+TTL).unwrap();
        assert!(ledger.entries.is_empty());
    }
}
