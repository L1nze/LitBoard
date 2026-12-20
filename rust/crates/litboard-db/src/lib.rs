//! LitBoard 主 SQLite 存储层：WAL、v1→v8 迁移、增量签名保存、冲突检测与 fail-closed 完整性守卫。

#![forbid(unsafe_code)]

mod delta;
pub mod migrate;
mod read;
mod write;

use delta::apply_delta_tx;
use litboard_core::{WorkspaceSignatures, workspace_signatures};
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
    apply_incremental, delete_paper_cascade, write_folder, write_note, write_paper,
    write_saved_search, write_tag_color,
};

pub use delta::WorkspaceDelta;
pub use migrate::DB_VERSION;
pub use read::quick_check_healthy;

/// 数据库错误（损坏错误带 `LITBOARD_DB_CORRUPT`，并发冲突带 `LITBOARD_CONFLICT`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbError {
    /// 检测到损坏或孤儿 WAL，拒绝覆盖或建空库。
    Corrupt(String),
    /// 检测到并发保存冲突，拒绝覆盖对端提交。
    Conflict(Vec<SaveConflict>),
    /// 常规 SQLite 或 IO 错误。
    Io(String),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(msg) => write!(f, "LITBOARD_DB_CORRUPT: {msg}"),
            Self::Conflict(items) => {
                let list: Vec<String> = items.iter().map(|c| format!("{}:{}", c.collection, c.id)).collect();
                write!(f, "LITBOARD_CONFLICT: {}", list.join(", "))
            }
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
#[derive(Debug, Clone, Default)]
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
    /// 提交后的最新签名表（全量保存返回全集，delta 保存返回本次写入子集）。
    pub signatures: WorkspaceSignatures,
}

impl SaveReceipt {
    /// 若本次保存检测到并发冲突，返回标准化错误码 `LITBOARD_CONFLICT`。
    pub fn error_code(&self) -> Option<&'static str> {
        (!self.conflicts.is_empty()).then_some("LITBOARD_CONFLICT")
    }

    /// 在存在并发冲突时将回执转为 `DbError::Conflict`（`LITBOARD_CONFLICT`）。
    pub fn into_result(self) -> Result<Self, DbError> {
        if self.conflicts.is_empty() { Ok(self) } else { Err(DbError::Conflict(self.conflicts)) }
    }
}

/// LitBoard 主 SQLite 数据库句柄（结合 `PRAGMA data_version` 校验跨连接并发变更）。
pub struct LibraryDb {
    path: PathBuf,
    conn: Connection,
    signatures_cache: Option<(i64, WorkspaceSignatures)>,
    commit_revision: u64,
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
        Ok(Self { path: file, conn, signatures_cache: None, commit_revision: 0 })
    }

    /// 返回主库磁盘路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 返回当前连接的 `PRAGMA data_version`（跨连接提交后自动递增）。
    pub fn data_version(&self) -> Result<i64, DbError> {
        read_data_version(&self.conn)
    }

    /// 返回本句柄累计提交版本号（供外部缓存失效联动）。
    pub fn commit_revision(&self) -> u64 {
        self.commit_revision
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

    /// 在同一读快照内加载工作区并预热签名缓存，避免首次增量保存二次全库扫描。
    pub fn load_state_with_signatures(&mut self) -> Result<(WorkspaceSnapshot, WorkspaceSignatures), DbError> {
        self.conn.execute_batch("BEGIN DEFERRED").map_err(|e| DbError::Io(e.to_string()))?;
        let step = (|| {
            let ws = self.load_state()?;
            let ver = read_data_version(&self.conn)?;
            Ok((ws, ver))
        })();
        match step {
            Ok((ws, ver)) => {
                let _ = self.conn.execute_batch("COMMIT");
                let sigs = workspace_signatures(&ws);
                self.signatures_cache = Some((ver, sigs.clone()));
                Ok((ws, sigs))
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// 实体级增量保存（先取 `BEGIN IMMEDIATE` 再检 `data_version`，杜绝跨连接 TOCTOU 竞态）。
    pub fn save_state(
        &mut self,
        incoming: WorkspaceSnapshot,
        base: Option<&WorkspaceSignatures>,
    ) -> Result<SaveReceipt, DbError> {
        let ws = normalize_workspace(incoming);
        let next = workspace_signatures(&ws);
        let now = now_ms();
        let mut rcpt = SaveReceipt::default();
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| DbError::Io(e.to_string()))?;
        let res = (|| -> Result<(i64, WorkspaceSignatures), DbError> {
            let tx_ver = read_data_version(&self.conn)?;
            let current = match &self.signatures_cache {
                Some((v, sigs)) if *v == tx_ver => sigs.clone(),
                _ => workspace_signatures(&self.load_state()?),
            };
            let mut result_sigs = current.clone();
            apply_incremental(&self.conn, &ws, base, &current, &next, &mut result_sigs, &mut rcpt, now)?;
            Ok((tx_ver, result_sigs))
        })();
        match res {
            Ok((tx_ver, result_sigs)) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                self.commit_revision += 1;
                self.signatures_cache = Some((tx_ver, result_sigs.clone()));
                rcpt.signatures = result_sigs;
                Ok(rcpt)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// 按变更实体集合执行 O(|delta|) 增量保存与跨连接冲突检测。
    pub fn save_delta(
        &mut self,
        delta: &WorkspaceDelta,
        base: Option<&WorkspaceSignatures>,
    ) -> Result<SaveReceipt, DbError> {
        if delta.is_empty() {
            return Ok(SaveReceipt::default());
        }
        let now = now_ms();
        let mut rcpt = SaveReceipt::default();
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| DbError::Io(e.to_string()))?;
        let res = (|| -> Result<(i64, Option<WorkspaceSignatures>), DbError> {
            let tx_ver = read_data_version(&self.conn)?;
            let mut cached = self.signatures_cache.take().and_then(|(v, s)| (v == tx_ver).then_some(s));
            apply_delta_tx(&self.conn, delta, base, cached.as_mut(), &mut rcpt, now)?;
            Ok((tx_ver, cached))
        })();
        match res {
            Ok((tx_ver, cached)) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                self.commit_revision += 1;
                self.signatures_cache = cached.map(|s| (tx_ver, s));
                Ok(rcpt)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                self.signatures_cache = None;
                Err(err)
            }
        }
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
        let step = (|| -> Result<i64, String> {
            let tx_ver = read_data_version(&self.conn).map_err(|e| e.to_string())?;
            for p in &ws.papers { write_paper(&self.conn, p, now)?; }
            for n in &ws.notes { write_note(&self.conn, n)?; }
            for f in &ws.folders { write_folder(&self.conn, f, now)?; }
            for s in &ws.saved_searches { write_saved_search(&self.conn, s)?; }
            for r in &ws.tag_color_records { write_tag_color(&self.conn, r)?; }
            Ok(tx_ver)
        })();
        match step {
            Ok(tx_ver) => {
                self.conn.execute_batch("COMMIT").map_err(|e| DbError::Io(e.to_string()))?;
                self.commit_revision += 1;
                let sigs = workspace_signatures(&ws);
                self.signatures_cache = Some((tx_ver, sigs.clone()));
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
                self.commit_revision += 1;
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
        if let Some(obj) = val.as_object_mut() { obj.insert("lastReadAt".into(), Value::from(at)); }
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

/// 读取当前 Unix 毫秒时间戳。
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
