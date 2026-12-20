//! LitBoard 主 SQLite 存储层：WAL、v1→v8 迁移、增量签名保存、冲突检测与 fail-closed 完整性守卫。

#![forbid(unsafe_code)]

pub mod migrate;
mod read;
mod write;

use litboard_core::{SaveVerdict, WorkspaceSignatures, decide_entity_save, workspace_signatures};
use litboard_model::{WorkspaceSnapshot, normalize_workspace};
use migrate::migrate_schema;
use read::{
    read_data_version, read_folders, read_notes, read_papers, read_saved_searches, read_tag_colors,
};
use rusqlite::{Connection, params};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use write::{
    delete_paper_cascade, write_folder, write_note, write_paper, write_saved_search,
    write_tag_color,
};

pub use migrate::DB_VERSION;
pub use read::quick_check_healthy;

/// 数据库错误（损坏错误带 `LITBOARD_DB_CORRUPT` 标记，严格 fail-closed）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbError {
    /// 检测到损坏或孤儿 WAL，拒绝覆盖或建空库。
    Corrupt(String),
    /// 常规 SQLite 或 IO 错误。
    Io(String),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(msg) => write!(f, "LITBOARD_DB_CORRUPT: {msg}"),
            Self::Io(msg) => write!(f, "db error: {msg}"),
        }
    }
}

impl std::error::Error for DbError {}

/// 单条增量保存冲突记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveConflict {
    /// 集合名（`papers` / `notes` / `folders` / `savedSearches` / `tagColorRecords`）。
    pub collection: &'static str,
    /// 冲突实体主键。
    pub id: String,
}

/// 增量保存回执。
#[derive(Debug, Clone)]
pub struct SaveReceipt {
    /// 本次写入文献数。
    pub papers_written: usize,
    /// 本次写入笔记数。
    pub notes_written: usize,
    /// 本次写入目录数。
    pub folders_written: usize,
    /// 本次写入智能检索数。
    pub searches_written: usize,
    /// 本次写入标签颜色数。
    pub tag_colors_written: usize,
    /// 检测到的并发冲突列表。
    pub conflicts: Vec<SaveConflict>,
    /// 提交后的最新全库签名表。
    pub signatures: WorkspaceSignatures,
}

/// LitBoard 主 SQLite 数据库句柄（结合 `PRAGMA data_version` 校验跨连接并发变更）。
pub struct LibraryDb {
    path: PathBuf,
    conn: Connection,
    signatures_cache: Option<(i64, WorkspaceSignatures)>,
}

impl LibraryDb {
    /// 打开或创建 `<base_dir>/litboard.sqlite`，执行 fail-closed 完整性校验与 v1→v8 迁移。
    pub fn open(base_dir: &Path) -> Result<Self, DbError> {
        fs::create_dir_all(base_dir).map_err(|e| DbError::Io(e.to_string()))?;
        let file = base_dir.join("litboard.sqlite");
        let wal = PathBuf::from(format!("{}-wal", file.display()));
        if !file.exists() && wal.exists() {
            return Err(DbError::Corrupt("主库缺失但存在 WAL 残留，已原样保留".into()));
        }
        if file.exists() && !quick_check_healthy(&file) {
            return Err(DbError::Corrupt("quick_check 未通过，已原样保留主库/WAL/SHM".into()));
        }
        let conn = Connection::open(&file).map_err(|e| DbError::Corrupt(e.to_string()))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
            .map_err(|e| DbError::Corrupt(e.to_string()))?;
        migrate_schema(&conn, &file).map_err(DbError::Corrupt)?;
        Ok(Self { path: file, conn, signatures_cache: None })
    }

    /// 返回主库磁盘路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读取并归一化完整工作区快照（损坏 JSON 严格 fail-closed）。
    pub fn load_state(&self) -> Result<WorkspaceSnapshot, DbError> {
        let papers = read_papers(&self.conn)?;
        let notes = read_notes(&self.conn)?;
        let folders = read_folders(&self.conn)?;
        let saved_searches = read_saved_searches(&self.conn)?;
        let tag_color_records = read_tag_colors(&self.conn)?;
        Ok(normalize_workspace(WorkspaceSnapshot {
            papers, notes, folders, saved_searches,
            tag_colors: BTreeMap::new(), tag_color_records,
        }))
    }

    /// 实体级增量保存（带 `baseSignatures` 并发冲突检测，跨连接写入时自动刷新签名基线）。
    pub fn save_state(
        &mut self,
        incoming: WorkspaceSnapshot,
        base: Option<&WorkspaceSignatures>,
    ) -> Result<SaveReceipt, DbError> {
        let ws = normalize_workspace(incoming);
        let data_ver = read_data_version(&self.conn)?;
        let current = match &self.signatures_cache {
            Some((cached_ver, sigs)) if *cached_ver == data_ver => sigs.clone(),
            _ => workspace_signatures(&self.load_state()?),
        };
        let next = workspace_signatures(&ws);
        let mut result_sigs = current.clone();
        let now = now_ms();
        let mut rcpt = SaveReceipt {
            papers_written: 0, notes_written: 0, folders_written: 0,
            searches_written: 0, tag_colors_written: 0, conflicts: Vec::new(),
            signatures: WorkspaceSignatures::default(),
        };
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| DbError::Io(e.to_string()))?;
        let res = self.apply_incremental(&ws, base, &current, &next, &mut result_sigs, &mut rcpt, now);
        match res {
            Ok(()) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                let new_ver = read_data_version(&self.conn)?;
                self.signatures_cache = Some((new_ver, result_sigs.clone()));
                rcpt.signatures = result_sigs;
                Ok(rcpt)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// 在事务内逐集合裁决并写入差异实体。
    #[allow(clippy::too_many_arguments)]
    fn apply_incremental(&self, ws: &WorkspaceSnapshot, base: Option<&WorkspaceSignatures>, current: &WorkspaceSignatures, next: &WorkspaceSignatures, result_sigs: &mut WorkspaceSignatures, rcpt: &mut SaveReceipt, now: i64) -> Result<(), DbError> {
        for p in &ws.papers {
            let k = p.id.as_str();
            let sig = &next.papers[k];
            match decide_entity_save(base.and_then(|b| b.papers.get(k)).map(String::as_str), current.papers.get(k).map(String::as_str), sig) {
                SaveVerdict::Skip => {}
                SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "papers", id: k.to_owned() }),
                SaveVerdict::Write => { write_paper(&self.conn, p, now).map_err(DbError::Io)?; result_sigs.papers.insert(k.to_owned(), sig.clone()); rcpt.papers_written += 1; }
            }
        }
        for n in &ws.notes {
            let sig = &next.notes[&n.id];
            match decide_entity_save(base.and_then(|b| b.notes.get(&n.id)).map(String::as_str), current.notes.get(&n.id).map(String::as_str), sig) {
                SaveVerdict::Skip => {}
                SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "notes", id: n.id.clone() }),
                SaveVerdict::Write => { write_note(&self.conn, n).map_err(DbError::Io)?; result_sigs.notes.insert(n.id.clone(), sig.clone()); rcpt.notes_written += 1; }
            }
        }
        for f in &ws.folders {
            let sig = &next.folders[&f.id];
            match decide_entity_save(base.and_then(|b| b.folders.get(&f.id)).map(String::as_str), current.folders.get(&f.id).map(String::as_str), sig) {
                SaveVerdict::Skip => {}
                SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "folders", id: f.id.clone() }),
                SaveVerdict::Write => { write_folder(&self.conn, f, now).map_err(DbError::Io)?; result_sigs.folders.insert(f.id.clone(), sig.clone()); rcpt.folders_written += 1; }
            }
        }
        self.apply_incremental_meta(ws, base, current, next, result_sigs, rcpt)
    }

    /// 裁决并写入智能检索与标签颜色差异。
    fn apply_incremental_meta(&self, ws: &WorkspaceSnapshot, base: Option<&WorkspaceSignatures>, current: &WorkspaceSignatures, next: &WorkspaceSignatures, result_sigs: &mut WorkspaceSignatures, rcpt: &mut SaveReceipt) -> Result<(), DbError> {
        for s in &ws.saved_searches {
            let sig = &next.saved_searches[&s.id];
            match decide_entity_save(base.and_then(|b| b.saved_searches.get(&s.id)).map(String::as_str), current.saved_searches.get(&s.id).map(String::as_str), sig) {
                SaveVerdict::Skip => {}
                SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "savedSearches", id: s.id.clone() }),
                SaveVerdict::Write => { write_saved_search(&self.conn, s).map_err(DbError::Io)?; result_sigs.saved_searches.insert(s.id.clone(), sig.clone()); rcpt.searches_written += 1; }
            }
        }
        for r in &ws.tag_color_records {
            let sig = &next.tag_color_records[&r.tag];
            match decide_entity_save(base.and_then(|b| b.tag_color_records.get(&r.tag)).map(String::as_str), current.tag_color_records.get(&r.tag).map(String::as_str), sig) {
                SaveVerdict::Skip => {}
                SaveVerdict::Conflict => rcpt.conflicts.push(SaveConflict { collection: "tagColorRecords", id: r.tag.clone() }),
                SaveVerdict::Write => { write_tag_color(&self.conn, r).map_err(DbError::Io)?; result_sigs.tag_color_records.insert(r.tag.clone(), sig.clone()); rcpt.tag_colors_written += 1; }
            }
        }
        Ok(())
    }

    /// 整库替换工作区（供显式备份恢复或初始导入使用）。
    pub fn replace_state(&mut self, incoming: WorkspaceSnapshot) -> Result<WorkspaceSignatures, DbError> {
        let ws = normalize_workspace(incoming);
        let now = now_ms();
        self.conn.execute_batch(
            "BEGIN IMMEDIATE; DELETE FROM papers; DELETE FROM authors; DELETE FROM tags; DELETE FROM folder_items;
             DELETE FROM attachments; DELETE FROM annotations; DELETE FROM notes;
             DELETE FROM folders; DELETE FROM saved_searches; DELETE FROM tag_colors;",
        ).map_err(|e| DbError::Io(e.to_string()))?;
        let step = (|| -> Result<(), String> {
            for p in &ws.papers { write_paper(&self.conn, p, now)?; }
            for n in &ws.notes { write_note(&self.conn, n)?; }
            for f in &ws.folders { write_folder(&self.conn, f, now)?; }
            for s in &ws.saved_searches { write_saved_search(&self.conn, s)?; }
            for r in &ws.tag_color_records { write_tag_color(&self.conn, r)?; }
            Ok(())
        })();
        match step {
            Ok(()) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                let sigs = workspace_signatures(&ws);
                let new_ver = read_data_version(&self.conn)?;
                self.signatures_cache = Some((new_ver, sigs.clone()));
                Ok(sigs)
            }
            Err(e) => { let _ = self.conn.execute_batch("ROLLBACK"); Err(DbError::Io(e)) }
        }
    }

    /// 永久硬删除单篇文献（连同子表、全文索引、附属笔记与阅读位置）。
    pub fn delete_paper(&mut self, paper_id: &str) -> Result<(), DbError> {
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| DbError::Io(e.to_string()))?;
        match delete_paper_cascade(&self.conn, paper_id) {
            Ok(()) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                self.signatures_cache = None;
                Ok(())
            }
            Err(e) => { let _ = self.conn.execute_batch("ROLLBACK"); Err(DbError::Io(e)) }
        }
    }

    /// 轻量更新 `lastReadAt`（不触发签名缓存失效）。
    pub fn record_read_at(&self, paper_id: &str, at: i64) -> Result<bool, DbError> {
        let raw: Option<String> = self.conn
            .query_row("SELECT data FROM papers WHERE id = ?1", [paper_id], |r| r.get(0)).ok();
        let Some(text) = raw else { return Ok(false) };
        let mut val: Value = serde_json::from_str(&text).map_err(|e| DbError::Corrupt(e.to_string()))?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("lastReadAt".into(), Value::from(at));
        }
        let updated = serde_json::to_string(&val).map_err(|e| DbError::Io(e.to_string()))?;
        self.conn.execute("UPDATE papers SET data = ?1 WHERE id = ?2", params![updated, paper_id])
            .map_err(|e| DbError::Io(e.to_string()))?;
        Ok(true)
    }

    /// 写入 `settings` 键值（含阅读位置 `readpos:*`）。
    pub fn set_setting(&self, key: &str, value: &Value) -> Result<(), DbError> {
        let json = serde_json::to_string(value).map_err(|e| DbError::Io(e.to_string()))?;
        self.conn.execute("INSERT INTO settings(key, value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, json])
            .map_err(|e| DbError::Io(e.to_string()))?;
        Ok(())
    }

    /// 读取 `settings` 键值。
    pub fn get_setting(&self, key: &str) -> Result<Option<Value>, DbError> {
        let raw: Option<String> = self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).ok();
        raw.map(|s| serde_json::from_str(&s).map_err(|e| DbError::Io(e.to_string()))).transpose()
    }

    /// 归档 WAL 以便安全快照复制。
    pub fn checkpoint_wal(&self) -> Result<(), DbError> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(|e| DbError::Io(e.to_string()))
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
