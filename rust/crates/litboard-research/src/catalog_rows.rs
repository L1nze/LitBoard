//! SQL 查询的行、单元格和最终 JSON 输出预算。

use super::*;
use rusqlite::{Row, Statement, types::ValueRef};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const MAX_CELL_CHARS: usize = 1800;
const MAX_COLUMN_BYTES: usize = 128;
const METADATA_RESERVE: usize = 900;

/// 按偏移、行数及字节预算返回 SQL 结果页。
pub(super) fn page(mut stmt: Statement<'_>, limit: usize, offset: usize, cancel: &CancelToken, deadline: Instant) -> Result<Value, ResearchError> {
    let columns = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
    if columns.is_empty() || columns.iter().any(|name| name.len() > MAX_COLUMN_BYTES) || columns.iter().collect::<BTreeSet<_>>().len() != columns.len() {
        return Err(invalid("查询列名过长或重复，请使用简短且唯一的 AS 别名"));
    }
    let mut cursor = stmt.query([])?;
    let mut rows = Vec::new();
    let mut used = serde_json::to_vec(&columns)?.len() + METADATA_RESERVE;
    if used >= CATALOG_OUTPUT_BYTES { return Err(invalid("查询列名超出输出预算，请选择更少列或简短别名")); }
    let mut cells_trimmed = false;
    for _ in 0..offset {
        check(cancel, deadline)?;
        if cursor.next()?.is_none() { return Ok(envelope(columns, rows, offset, false, false)); }
    }
    while let Some(row) = cursor.next()? {
        check(cancel, deadline)?;
        if rows.len() == limit { return Ok(envelope(columns, rows, offset, true, cells_trimmed)); }
        let room = CATALOG_OUTPUT_BYTES.saturating_sub(used);
        let Some((value, trimmed, bytes)) = fit_row(row, &columns, room, rows.is_empty())? else {
            if rows.is_empty() { return Err(invalid("单行超出输出预算，请选择较少列或缩短文本")); }
            return Ok(envelope(columns, rows, offset, true, cells_trimmed));
        };
        used += bytes;
        cells_trimmed |= trimmed;
        rows.push(value);
    }
    check(cancel, deadline)?;
    Ok(envelope(columns, rows, offset, false, cells_trimmed))
}

/// 检查目录查询是否取消或超时。
fn check(cancel: &CancelToken, deadline: Instant) -> Result<(), ResearchError> {
    if cancel.is_cancelled() || Instant::now() >= deadline { return Err(invalid("查询已取消或超过时间预算")); }
    Ok(())
}

/// 按剩余输出预算尝试编码并裁剪单行结果。
fn fit_row(row: &Row<'_>, columns: &[String], room: usize, first: bool) -> Result<Option<(Value, bool, usize)>, ResearchError> {
    for limit in [MAX_CELL_CHARS, 512, 128, 32, 0] {
        let (value, trimmed) = encode_row(row, columns, limit)?;
        let bytes = serde_json::to_vec(&value)?.len() + 1;
        if bytes <= room { return Ok(Some((value, trimmed, bytes))); }
        if !first { return Ok(None); }
    }
    Ok(None)
}

/// 将查询行按列名编码为 JSON 并标记截断。
fn encode_row(row: &Row<'_>, columns: &[String], limit: usize) -> Result<(Value, bool), ResearchError> {
    let mut result = Map::new();
    let mut trimmed = false;
    for (index, name) in columns.iter().enumerate() {
        let (value, shortened) = cell(row.get_ref(index)?, limit);
        result.insert(name.clone(), value);
        trimmed |= shortened;
    }
    Ok((Value::Object(result), trimmed))
}

/// 按字符数裁剪文本并附截断说明。
pub(super) fn clip_text(raw: &str, limit: usize) -> (String, bool) {
    if let Some((end, _)) = raw.char_indices().nth(limit) {
        (format!("{}<truncated: first {limit} of {} chars>", &raw[..end], raw.chars().count()), true)
    } else { (raw.to_owned(), false) }
}

/// 将 SQLite 单元格转换为有界 JSON 值。
fn cell(value: ValueRef<'_>, limit: usize) -> (Value, bool) {
    match value {
        ValueRef::Null => (Value::Null, false),
        ValueRef::Integer(n) => (json!(n), false),
        ValueRef::Real(n) if n.is_finite() => (json!(n), false),
        ValueRef::Real(n) => (json!(n.to_string()), false),
        ValueRef::Blob(blob) => (json!(format!("<BLOB {} bytes>", blob.len())), false),
        ValueRef::Text(bytes) => {
            let (text, trimmed) = clip_text(&String::from_utf8_lossy(bytes), limit);
            (json!(text), trimmed)
        }
    }
}

/// 封装结果页、续页偏移及截断提示。
fn envelope(columns: Vec<String>, rows: Vec<Value>, offset: usize, more: bool, shortened: bool) -> Value {
    let mut notes = Vec::new();
    if more { notes.push("还有查询结果；使用 nextOffset 继续，保持原 SQL 和排序"); }
    if shortened { notes.push("部分文本单元格已截断；需要完整文本时请使用 substr 分段获取"); }
    json!({"ok":true,"columns":columns,"rows":rows,"offset":offset,"returned":rows.len(),
        "nextOffset":more.then_some(offset + rows.len()),"truncated":more || shortened,"notes":notes})
}
