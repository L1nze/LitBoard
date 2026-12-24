//! 已知旧调研库的逻辑内容核对，忽略可再生 FTS 影子表。

use rusqlite::{Connection, OpenFlags, types::ValueRef};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) struct Inspection {
    pub path: PathBuf,
    pub fingerprint: String,
    pub has_data: bool,
    conn: Connection,
    version: i64,
}

/// 将 SQLite 错误转为可展示的核查提示。
fn error(err: impl ToString) -> String {
    err.to_string()
}

impl Inspection {
    /// 在同一 SQLite 读事务内校验结构、完整性和持久数据。
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let conn =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(error)?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(error)?;
        let tx = conn.unchecked_transaction().map_err(error)?;
        let version = data_version(&tx)?;
        verify_schema(&tx)?;
        verify_integrity(&tx)?;
        let (fingerprint, has_data) = fingerprint(&tx)?;
        tx.commit().map_err(error)?;
        let inspected = Self {
            path: path.to_owned(),
            fingerprint,
            has_data,
            conn,
            version,
        };
        inspected.verify_unchanged()?;
        Ok(inspected)
    }

    /// 核对同一连接的版本，发现并发变动时停止迁移。
    pub(super) fn verify_unchanged(&self) -> Result<(), String> {
        if data_version(&self.conn)? != self.version {
            return Err(format!(
                "调研库核查期间发生变化，请重试：{}",
                self.path.display()
            ));
        }
        Ok(())
    }
}

/// 读取连接当前可见的数据版本。
fn data_version(conn: &Connection) -> Result<i64, String> {
    conn.query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(error)
}

/// 仅接受旧版 LitBoard 已有的题录基础表结构。
fn verify_schema(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn.prepare("PRAGMA table_info(works)").map_err(error)?;
    let columns = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    if ["id", "title", "created_at", "updated_at"]
        .iter()
        .any(|name| !columns.iter().any(|c| c == name))
    {
        return Err("该文件不是可识别的 LitBoard 调研库（缺少 works 基础结构）".into());
    }
    Ok(())
}

/// 检查旧库完整性，任何非 ok 结果都拒绝迁移。
fn verify_integrity(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn.prepare("PRAGMA integrity_check").map_err(error)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(error)?;
    let mut seen = false;
    for result in rows {
        if result.map_err(error)? != "ok" {
            return Err("旧调研库完整性校验失败，原文件已保留".into());
        }
        seen = true;
    }
    if !seen {
        return Err("调研库完整性校验无结果".into());
    }
    Ok(())
}

/// 比较真实持久数据，而非 SQLite 文件布局、页数或 WAL 字节。
fn fingerprint(conn: &Connection) -> Result<(String, bool), String> {
    let mut stmt=conn.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table' AND name NOT GLOB 'sqlite_*' ORDER BY name COLLATE BINARY").map_err(error)?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let mut hash = Sha256::new();
    let mut has_data = false;
    for name in names {
        has_data |= hash_table(conn, &name, &mut hash)?;
    }
    Ok((hex::encode(hash.finalize()), has_data))
}

/// 安全引用 SQLite 表名或列名。
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 仅对有数据的表记录表名、字段及有序内容。
fn hash_table(conn: &Connection, name: &str, hash: &mut Sha256) -> Result<bool, String> {
    let table = quote_ident(name);
    let exists: bool = conn
        .query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table})"), [], |r| {
            r.get(0)
        })
        .map_err(error)?;
    if !exists {
        return Ok(false);
    }
    let probe = conn
        .prepare(&format!("SELECT * FROM {table} LIMIT 0"))
        .map_err(error)?;
    let columns = probe.column_names().collect::<Vec<_>>();
    hash_header(hash, name, &columns);
    hash_rows(conn, &table, &columns, hash)?;
    hash.update([0xA2]);
    Ok(true)
}

/// 写入表及列名的长度前缀和表开始标记。
fn hash_header(hash: &mut Sha256, name: &str, columns: &[&str]) {
    hash.update([0xA0]);
    field(hash, name.as_bytes());
    hash.update((columns.len() as u64).to_be_bytes());
    for column in columns {
        field(hash, column.as_bytes());
    }
}

/// 按固定二进制排序逐行计算类型敏感指纹。
fn hash_rows(
    conn: &Connection,
    table: &str,
    columns: &[&str],
    hash: &mut Sha256,
) -> Result<(), String> {
    let order = columns
        .iter()
        .map(|c| format!("{} COLLATE BINARY", quote_ident(c)))
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))
        .map_err(error)?;
    let mut rows = stmt.query([]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        hash.update([0xA1]);
        for i in 0..columns.len() {
            hash_value(hash, row.get_ref(i).map_err(error)?);
        }
    }
    Ok(())
}

/// 写入长度前缀，区分任意字节字段的边界。
fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

/// 保持 SQLite 值的类型与原始字节含义。
fn hash_value(hash: &mut Sha256, value: ValueRef<'_>) {
    match value {
        ValueRef::Null => hash.update([0]),
        ValueRef::Integer(n) => {
            hash.update([1]);
            hash.update(n.to_be_bytes());
        }
        ValueRef::Real(n) => {
            hash.update([2]);
            hash.update(n.to_bits().to_be_bytes());
        }
        ValueRef::Text(bytes) => {
            hash.update([3]);
            field(hash, bytes);
        }
        ValueRef::Blob(bytes) => {
            hash.update([4]);
            field(hash, bytes);
        }
    }
}
