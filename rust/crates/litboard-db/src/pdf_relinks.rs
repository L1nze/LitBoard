//! PDF 改名前复核写锁内的附件路径引用。

use crate::{DbError, io};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 拒绝仍由其他附件引用的源路径和目标路径。
pub(super) fn validate(conn: &Connection, paths: &[(&Path, &Path, &str, &str)]) -> Result<(), DbError> {
    let mut owned = HashMap::new();
    for &(from, to, paper, attachment) in paths {
        for path in [from, to] {
            let path = path_key(path);
            if owned.insert(path, (paper, attachment)).is_some() {
                return Err(io("待处理 PDF 共享文件路径"));
            }
        }
    }
    let mut statement = conn.prepare_cached("SELECT path, paper_id, id FROM attachments WHERE path <> ''").map_err(io)?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    }).map_err(io)?;
    for row in rows {
        let (path, paper, attachment) = row.map_err(io)?;
        if owned.get(&path_key(Path::new(&path))).is_some_and(|owner| *owner != (paper.as_str(), attachment.as_str())) {
            return Err(io("PDF 路径仍被其他附件引用，未重命名"));
        }
    }
    Ok(())
}

/// 识别同一路径的规范拼写和符号链接别名。
fn path_key(path: &Path) -> PathBuf {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if cfg!(windows) { PathBuf::from(path.to_string_lossy().to_lowercase()) } else { path }
}
