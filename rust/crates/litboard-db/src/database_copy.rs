//! 只读源库的一致性快照、独占发布与搬移期间的版本核对。

use super::{DbError, copy_connection, io, read_data_version};
use rusqlite::{Connection, OpenFlags};
use std::fs::{self, File, Metadata};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 根调研库的本地迁移来源记录，随根库搬移。
pub const RESEARCH_MIGRATION_RECORD: &str = "research.db.litboard-migration.json";

/// 拒绝 LitMCP 缓存及潜在路径跳转，返回已存在目录的规范路径。
pub fn validate_research_directory(path: &Path) -> Result<Option<PathBuf>, DbError> {
    reject_cache(path)?;
    let Some(meta) = metadata(path)? else {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            validate_research_directory(parent)?;
        }
        return Ok(None);
    };
    if !meta.is_dir() || is_link(&meta) {
        return Err(io(format!("调研库目录不是普通目录：{}", path.display())));
    }
    let canonical = path.canonicalize().map_err(io)?;
    reject_cache(&canonical)?;
    Ok(Some(canonical))
}

/// 拒绝路径中的 LitMCP 缓存目录名称。
fn reject_cache(path: &Path) -> Result<(), DbError> {
    if path.components().any(|part| matches!(part,Component::Normal(name) if name.eq_ignore_ascii_case(".ai_cache") || name.eq_ignore_ascii_case(".ai-cache"))) {
        return Err(io("调研库目录不能位于 LitMCP 的 .ai_cache / .AI-CACHE 中"));
    }
    Ok(())
}

/// 读取文件自身元数据，明确区分缺失与其他 I/O 错误。
fn metadata(path: &Path) -> Result<Option<Metadata>, DbError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

/// 识别符号链接与 Windows 重解析点。
fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// 仅接受明确路径上的普通文件（包括迁移记录及 SQLite 日志）。
pub fn research_file_exists(path: &Path) -> Result<bool, DbError> {
    let parent = path.parent().ok_or_else(|| io("调研库文件缺少目录"))?;
    if validate_research_directory(parent)?.is_none() {
        return Ok(false);
    }
    let Some(meta) = metadata(path)? else {
        return Ok(false);
    };
    if !meta.is_file() || is_link(&meta) {
        return Err(io(format!("调研库文件不是普通文件：{}", path.display())));
    }
    Ok(true)
}

/// 主库缺失但存在日志时停止，防止将未恢复数据当作空库。
pub fn research_database_exists(path: &Path) -> Result<bool, DbError> {
    let exists = research_file_exists(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io("调研库文件名编码无效"))?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = path.with_file_name(format!("{name}{suffix}"));
        if research_file_exists(&sidecar)? && !exists {
            return Err(io(format!("调研库缺失但存在日志：{}", sidecar.display())));
        }
    }
    Ok(exists)
}

/// 已复制源库的同一连接版本，搬移发布前核对并发写入。
pub struct DatabaseCopyGuard {
    source: Connection,
    version: i64,
}

impl DatabaseCopyGuard {
    /// 活跃 WAL 可复制，复制期间新增提交会触发冲突。
    pub fn verify_unchanged(&self) -> Result<(), DbError> {
        if read_data_version(&self.source)? != self.version {
            return Err(io("调研库复制期间发生变化，请重试"));
        }
        Ok(())
    }
}

/// 为调研库生成独立的一致性副本，目标存在时拒绝覆盖（含空文件）。
pub fn copy_database(source: &Path, destination: &Path) -> Result<(), DbError> {
    copy_database_guarded(source, destination).map(|_| ())
}

/// 仅在目标一致性快照完整、源版本不变时独占安装，并保留版本核对句柄。
pub fn copy_database_guarded(
    source: &Path,
    destination: &Path,
) -> Result<DatabaseCopyGuard, DbError> {
    if !research_database_exists(source)? {
        return Err(io("调研库源文件不存在"));
    }
    if research_database_exists(destination)? {
        return Err(io(format!("目标调研库已经存在：{}", destination.display())));
    }
    let db = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(io)?;
    db.busy_timeout(Duration::from_secs(5)).map_err(io)?;
    let guard = DatabaseCopyGuard {
        version: read_data_version(&db)?,
        source: db,
    };
    let stage = CopyStage::create(destination)?;
    copy_connection(&guard.source, &stage.0)?;
    stage.verify_and_sync()?;
    guard.verify_unchanged()?;
    if research_database_exists(destination)? {
        return Err(io("目标调研库已被其他操作创建"));
    }
    fs::hard_link(&stage.0, destination).map_err(|e| io(format!("独占安装调研库失败：{e}")))?;
    Ok(guard)
}

/// 全量检查 SQLite 副本完整性，结果必须全为 ok。
fn verify_integrity(path: &Path) -> Result<(), DbError> {
    let probe = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(io)?;
    let mut statement = probe.prepare("PRAGMA integrity_check").map_err(io)?;
    let values = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(io)?;
    let mut seen = false;
    for value in values {
        if value.map_err(io)? != "ok" {
            return Err(io("调研库完整性校验失败"));
        }
        seen = true;
    }
    if !seen {
        return Err(io("调研库完整性校验未返回结果"));
    }
    Ok(())
}

struct CopyStage(PathBuf);
impl CopyStage {
    /// 在目标目录独占创建临时快照文件。
    fn create(destination: &Path) -> Result<Self, DbError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io)?
            .as_nanos();
        let parent = destination.parent().ok_or_else(|| io("目标路径缺少目录"))?;
        let stage = parent.join(format!(
            ".research-copy-{}-{stamp}-{}.sqlite",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        File::create_new(&stage).map_err(io)?;
        Ok(Self(stage))
    }

    /// 校验快照完整性并刷盘，供独占安装使用。
    fn verify_and_sync(&self) -> Result<(), DbError> {
        verify_integrity(&self.0)?;
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.0)
            .and_then(|f| f.sync_all())
            .map_err(io)
    }
}
impl Drop for CopyStage {
    /// 回收临时快照及其可能残留的 SQLite 日志。
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        if let Some(name) = self.0.file_name().and_then(|n| n.to_str()) {
            for suffix in ["-wal", "-shm", "-journal"] {
                let _ = fs::remove_file(self.0.with_file_name(format!("{name}{suffix}")));
            }
        }
    }
}
