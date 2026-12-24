//! LitBoard 主 SQLite 存储、事务与并发校验。

#![forbid(unsafe_code)]

mod delta;
mod delta_save;
mod folder_assignment;
mod pdf_relinks;
mod pdf_reading_status;
pub mod migrate;
mod read;
#[path = "receipt.rs"]
mod receipt;
#[path = "removals.rs"]
mod removals;
mod write;
#[path = "restore_fulltext.rs"]
mod restore_fulltext;
#[path = "fresh_pdf_merge.rs"]
mod fresh_pdf_merge;

use litboard_core::{WorkspaceSignatures, workspace_signatures};
use litboard_model::{WorkspaceSnapshot, normalize_workspace};
use migrate::migrate_schema;
use read::{read_data_version, read_folders, read_notes, read_papers, read_saved_searches, read_tag_colors};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use write::{apply_incremental, delete_paper_cascade, write_folder, write_note, write_paper, write_saved_search, write_tag_color};

pub use delta::WorkspaceDelta;
pub use migrate::DB_VERSION;
pub use read::quick_check_healthy;
pub use receipt::{DbError, SaveConflict, SaveReceipt};
pub use removals::{RemovedId, forget};

/// 统一转为读写错误。
fn io(error: impl ToString) -> DbError { DbError::Io(error.to_string()) }

/// 主数据库连接与签名缓存。
pub struct LibraryDb {
    path: PathBuf,
    conn: Connection,
    signatures_cache: Option<(i64, WorkspaceSignatures)>,
    commit_revision: u64,
}

impl LibraryDb {
    /// 校验并打开主库，执行必要的迁移。
    pub fn open(base_dir: &Path) -> Result<Self, DbError> {
        fs::create_dir_all(base_dir).map_err(io)?;
        let file = base_dir.join("litboard.sqlite");
        let wal = base_dir.join("litboard.sqlite-wal");
        if !file.try_exists().map_err(io)? && wal.try_exists().map_err(io)? {
            return Err(DbError::Corrupt("主库缺失但存在 WAL 残留，已原样保留".into()));
        }
        if file.try_exists().map_err(io)? && !quick_check_healthy(&file) {
            return Err(DbError::Corrupt("quick_check 未通过，已原样保留主库/WAL/SHM".into()));
        }
        let conn = Connection::open(&file).map_err(io)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
            .map_err(io)?;
        migrate_schema(&conn, &file).map_err(DbError::Corrupt)?;
        Ok(Self { path: file, conn, signatures_cache: None, commit_revision: 0 })
    }

    /// 返回主库磁盘路径。
    pub fn path(&self) -> &Path { &self.path }

    /// 返回跨连接数据版本。
    pub fn data_version(&self) -> Result<i64, DbError> { read_data_version(&self.conn) }

    /// 返回本连接累计提交版本。
    pub fn commit_revision(&self) -> u64 { self.commit_revision }

    /// 读取并归一化完整工作区快照。
    pub fn load_state(&self) -> Result<WorkspaceSnapshot, DbError> {
        Ok(normalize_workspace(WorkspaceSnapshot {
            papers: read_papers(&self.conn)?, notes: read_notes(&self.conn)?,
            folders: read_folders(&self.conn)?, saved_searches: read_saved_searches(&self.conn)?,
            tag_colors: BTreeMap::new(), tag_color_records: read_tag_colors(&self.conn)?,
        }))
    }

    /// 在同一读快照内加载工作区和签名基线。
    pub fn load_state_with_signatures(&mut self) -> Result<(WorkspaceSnapshot, WorkspaceSignatures), DbError> {
        let tx = self.conn.unchecked_transaction().map_err(io)?;
        let ws = self.load_state()?;
        let ver = read_data_version(&tx)?;
        tx.commit().map_err(io)?;
        let sigs = workspace_signatures(&ws);
        self.signatures_cache = Some((ver, sigs.clone()));
        Ok((ws, sigs))
    }

    /// 在同一读事务内确认同步版本及基线。
    pub fn verify_sync_base(&self, base: &WorkspaceSignatures, version: i64) -> Result<(), DbError> {
        let tx = self.conn.unchecked_transaction().map_err(io)?;
        if read_data_version(&tx)? != version { return Err(io("同步期间文献库已变化")); }
        let matches = match self.signatures_cache.as_ref() {
            Some((at, current)) if *at == version => current == base,
            _ => &workspace_signatures(&self.load_state()?) == base,
        };
        if !matches { return Err(io("本地文献库已被修改，请重新打开后再同步")); }
        tx.commit().map_err(io)
    }

    /// 持有写锁后再校验跨连接版本和删除基线。
    pub fn save_state(&mut self, incoming: WorkspaceSnapshot, base: Option<&WorkspaceSignatures>) -> Result<SaveReceipt, DbError> {
        let ws = normalize_workspace(incoming);
        self.write_full(&ws, base, false, false)
    }

    /// 保存归一化工作区，回执仅含本地基线。
    pub fn save_local(&mut self, ws: &WorkspaceSnapshot, base: &WorkspaceSignatures) -> Result<SaveReceipt, DbError> {
        self.write_full(ws, Some(base), true, false)
    }

    /// 搬移时拒绝局部提交并发变化的工作区。
    pub fn save_rebased(&mut self, ws: &WorkspaceSnapshot, base: &WorkspaceSignatures) -> Result<WorkspaceSignatures, DbError> {
        Ok(self.write_full(ws, Some(base), true, true)?.into_result()?.signatures)
    }

    /// 区分数据库缓存与调用者实际见过的行。
    fn write_full(&mut self, ws: &WorkspaceSnapshot, base: Option<&WorkspaceSignatures>, local: bool,
        strict: bool) -> Result<SaveReceipt, DbError> {
        let next = workspace_signatures(ws);
        let mut rcpt = SaveReceipt::default();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(io)?;
        let ver = read_data_version(&tx)?;
        let current = match self.signatures_cache.take() {
            Some((v, sigs)) if v == ver => sigs,
            _ => workspace_signatures(&self.load_state()?),
        };
        if strict && base != Some(&current) { return Err(io("搬移时库内容已变化，请重新打开后重试")); }
        let mut result = current.clone();
        apply_incremental(&tx, ws, base, &current, &next, &mut result, &mut rcpt, now_ms())?;
        rcpt.check_deletions()?;
        tx.commit().map_err(io)?;
        self.commit_revision += 1;
        rcpt.signatures = if local { next } else { result.clone() };
        self.signatures_cache = Some((ver, result));
        Ok(rcpt)
    }

    /// 整库替换工作区，保留设置及其他表。
    pub fn replace_state(&mut self, incoming: WorkspaceSnapshot) -> Result<WorkspaceSignatures, DbError> {
        self.replace_state_inner(normalize_workspace(incoming), None)
    }

    /// 在写事务内核对恢复确认时的数据库版本和工作区基线，并清理无法核实的正文索引。
    pub fn replace_state_checked(&mut self, incoming: WorkspaceSnapshot, base: &WorkspaceSignatures, version: i64,
        mut verify_attachment: impl FnMut(&Path, &str) -> bool) -> Result<WorkspaceSignatures, DbError> {
        let next = normalize_workspace(incoming);
        // 快照内核对旧关联，仅在释放读事务后进行文件哈希计算。
        let tx = self.conn.unchecked_transaction().map_err(io)?;
        let previous = self.load_state()?;
        if read_data_version(&tx)? != version || &workspace_signatures(&previous) != base {
            return Err(io("恢复确认期间文献库已变化，请重新打开文献库后重试"));
        }
        let candidates = restore_fulltext::candidates(&tx, &previous, &next)?;
        tx.commit().map_err(io)?;
        let stale = restore_fulltext::stale_indexes(candidates, &mut verify_attachment);
        self.replace_state_inner(next, Some((base, version, &stale)))
    }

    /// 事务内按需复查基线、清理索引并替换工作区。
    fn replace_state_inner(&mut self, ws: WorkspaceSnapshot, expected: Option<(&WorkspaceSignatures, i64, &[i64])>) -> Result<WorkspaceSignatures, DbError> {
        let now = now_ms();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(io)?;
        let ver = read_data_version(&tx)?;
        if let Some((base, version, stale)) = expected {
            if ver != version || &workspace_signatures(&self.load_state()?) != base {
                return Err(io("恢复确认期间文献库已变化，请重新打开文献库后重试"));
            }
            restore_fulltext::prune(&tx, stale)?;
        }
        tx.execute_batch(
            "DELETE FROM papers; DELETE FROM authors; DELETE FROM tags; DELETE FROM folder_items;
             DELETE FROM attachments; DELETE FROM annotations; DELETE FROM notes;
             DELETE FROM folders; DELETE FROM saved_searches; DELETE FROM tag_colors;",
        ).map_err(io)?;
        for p in &ws.papers { write_paper(&tx, p, now).map_err(io)?; }
        for n in &ws.notes { write_note(&tx, n).map_err(io)?; }
        for f in &ws.folders { write_folder(&tx, f, now).map_err(io)?; }
        for s in &ws.saved_searches { write_saved_search(&tx, s).map_err(io)?; }
        for r in &ws.tag_color_records { write_tag_color(&tx, r).map_err(io)?; }
        tx.commit().map_err(io)?;
        self.commit_revision += 1;
        let sigs = workspace_signatures(&ws);
        self.signatures_cache = Some((ver, sigs.clone()));
        Ok(sigs)
    }

    /// 永久删除单篇文献及关联数据。
    pub fn delete_paper(&mut self, paper_id: &str) -> Result<(), DbError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
        delete_paper_cascade(&tx, paper_id).map_err(io)?;
        tx.commit().map_err(io)?;
        self.commit_revision += 1;
        self.signatures_cache = None;
        Ok(())
    }

    /// 轻量更新阅读时间，保留签名缓存。
    pub fn record_read_at(&self, paper_id: &str, at: i64) -> Result<bool, DbError> {
        let affected = self.conn.execute(
            "UPDATE papers SET data = CASE
                WHEN json_type(data,'$.lastReadAt') = 'integer' AND json_extract(data,'$.lastReadAt') >= ?2 THEN data
                ELSE json_set(data,'$.lastReadAt',?2) END WHERE id = ?1",
            params![paper_id, at],
        ).map_err(io)?;
        Ok(affected != 0)
    }

    /// 写入设置或阅读位置。
    pub fn set_setting(&self, key: &str, value: &Value) -> Result<(), DbError> {
        let json = serde_json::to_string(value).map_err(io)?;
        self.conn.execute("INSERT INTO settings(key, value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, json])
            .map_err(io)?;
        Ok(())
    }

    /// 读取设置项。
    pub fn get_setting(&self, key: &str) -> Result<Option<Value>, DbError> {
        let raw: Option<String> = self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional().map_err(io)?;
        raw.map(|s| serde_json::from_str(&s).map_err(io)).transpose()
    }

    /// 生成包含已提交预写日志的一致性副本。
    pub fn vacuum_into(&self, destination: &Path) -> Result<(), DbError> {
        copy_connection(&self.conn, destination)
    }

    /// 归档日志，锁冲突时明确返回错误。
    pub fn checkpoint_wal(&self) -> Result<(), DbError> {
        let busy: i32 = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(io)?;
        if busy != 0 { return Err(io("数据库正忙，无法归档日志")); }
        Ok(())
    }
}

#[path = "database_copy.rs"]
mod database_copy;
pub use database_copy::{DatabaseCopyGuard, RESEARCH_MIGRATION_RECORD, copy_database, copy_database_guarded, research_database_exists, research_file_exists, validate_research_directory};

/// 通过在线压缩复制并检查目标库。
fn copy_connection(db: &Connection, destination: &Path) -> Result<(), DbError> {
    let path = destination.to_str().ok_or_else(|| io("目标路径编码无效"))?;
    db.execute("VACUUM INTO ?1", [path]).map_err(io)?;
    let probe = Connection::open_with_flags(destination, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(io)?;
    let result: String = probe.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(io)?;
    if result != "ok" { return Err(io("目标数据库校验失败")); }
    Ok(())
}

/// 读取当前毫秒时间戳。
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
