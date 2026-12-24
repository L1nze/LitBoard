//! SQLite 只读权限、运行限额、单语句和中文 FTS 辅助。

use super::*;
use rusqlite::config::DbConfig;
use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit;
use rusqlite::{Batch, Statement};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

/// 配置目录只读连接的安全策略和资源限额。
pub(super) fn configure(conn: &Connection) -> Result<(), ResearchError> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
    conn.busy_timeout(Duration::from_millis(200))?;
    for (limit, value) in [(Limit::SQLITE_LIMIT_LENGTH, 2_000_000), (Limit::SQLITE_LIMIT_SQL_LENGTH, CATALOG_SQL_BYTES as i32),
        (Limit::SQLITE_LIMIT_COLUMN, 64), (Limit::SQLITE_LIMIT_EXPR_DEPTH, 50), (Limit::SQLITE_LIMIT_COMPOUND_SELECT, 16),
        (Limit::SQLITE_LIMIT_VDBE_OP, 30_000), (Limit::SQLITE_LIMIT_FUNCTION_ARG, 32),
        (Limit::SQLITE_LIMIT_ATTACHED, 0), (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 4096),
        (Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 200), (Limit::SQLITE_LIMIT_WORKER_THREADS, 0)] { conn.set_limit(limit, value)?; }
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    Ok(())
}

/// 仅支持查询实际目录字段和安全 SQL 内置函数，拒绝其他表及所有写入动作。
pub(super) fn install(conn: &mut Connection) -> Result<Arc<AtomicBool>, ResearchError> {
    let fts_available = warm_fts(conn);
    let running = Arc::new(AtomicBool::new(false));
    let state = running.clone();
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        let allowed = match ctx.action {
            AuthAction::Select => true,
            // SQLite 对 COUNT(*) 等不读具体列的操作可能不传数据库名。
            AuthAction::Read { table_name, column_name } => (ctx.database_name == Some("main") || (ctx.database_name.is_none() && column_name.is_empty()))
                && allowed_read(table_name, column_name, fts_available, state.load(Ordering::Relaxed)),
            AuthAction::Function { function_name } => allowed_function(function_name),
            AuthAction::Pragma { pragma_name, pragma_value } => allowed_pragma(pragma_name, pragma_value, state.load(Ordering::Relaxed)),
            _ => false,
        };
        if allowed { Authorization::Allow } else { Authorization::Deny }
    }))?;
    Ok(running)
}

/// 仅预热宿主创建的 FTS5 索引，损坏或缺失的索引不影响普通 SQL 和统计。
fn warm_fts(conn: &Connection) -> bool {
    let definition = conn.query_row("SELECT sql FROM sqlite_schema WHERE name='works_fts' AND type='table'", [], |row| row.get::<_,String>(0));
    let Ok(definition) = definition else { return false };
    let lower = definition.to_ascii_lowercase();
    if !lower.starts_with("create virtual table") || !lower.contains(" using fts5(") && !lower.contains(" using fts5 (") { return false; }
    let Ok(mut stmt) = conn.prepare("SELECT work_id FROM works_fts LIMIT 0") else { return false };
    stmt.query([]).and_then(|mut rows| rows.next().map(|_| ())).is_ok()
}

/// 许可的表、列与 FTS5 可读虚表字段。
fn columns(table: &str) -> Option<&'static [&'static str]> {
    Some(match table {
        "works" => &["id", "doi", "title", "title_norm", "year", "pubdate", "type", "source_id", "source_name", "abstract", "snippet", "page_url", "lang", "cited_by", "is_oa", "oa_url", "authors_json", "refs_json", "concepts_json", "keywords_json", "created_at", "updated_at"],
        "ext_ids" => &["work_id", "kind", "value"],
        "merge_log" => &["old_id", "new_id", "at"],
        "field_provenance" => &["work_id", "field", "source", "fetched_at"],
        "searches" => &["id", "q", "filters_json", "result_count", "at"],
        "works_fulltext" => &["work_id", "content", "chars", "fetched_at"],
        "work_journals" => &["work_id", "venue", "issns_json", "rank_badge"],
        "works_fts" => &["work_id", "title", "abstract", "snippet", "fulltext", "rank", "works_fts"],
        "sqlite_master" | "sqlite_schema" => &["name", "type", "tbl_name"],
        "json_each" | "json_tree" => &["key", "value", "type", "atom", "id", "parent", "fullkey", "path", "json", "root"],
        _ => return None,
    })
}

/// 按表列白名单及索引状态判断读取权限。
fn allowed_read(table: &str, column: &str, fts_available: bool, executing: bool) -> bool {
    if table == "works_fts" && !fts_available { return false; }
    if fts_available && executing && matches!(table, "works_fts_data" | "works_fts_idx" | "works_fts_content" | "works_fts_docsize" | "works_fts_config") {
        return true;
    }
    columns(table).is_some_and(|cols| column.is_empty() || column == "ROWID" || column == "rowid" || cols.contains(&column))
}

/// 按执行状态校验 SQLite 诊断指令权限。
fn allowed_pragma(name: &str, value: Option<&str>, executing: bool) -> bool {
    if executing && name.eq_ignore_ascii_case("data_version") { return value.is_none(); }
    name.eq_ignore_ascii_case("table_info") && value.is_some_and(|name| columns(&name.to_ascii_lowercase()).is_some())
}

/// 判断 SQL 函数是否在安全白名单内。
fn allowed_function(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(),
        "abs" | "avg" | "count" | "sum" | "total" | "min" | "max" | "round" | "coalesce" | "nullif" | "ifnull" | "iif" |
        "lower" | "upper" | "length" | "substr" | "substring" | "instr" | "replace" | "trim" | "ltrim" | "rtrim" | "like" | "glob" |
        "concat" | "concat_ws" | "typeof" | "unicode" | "char" | "hex" | "quote" | "group_concat" | "string_agg" |
        "date" | "time" | "datetime" | "strftime" | "julianday" | "unixepoch" | "json" | "json_valid" | "json_extract" |
        "json_type" | "json_array_length" | "json_group_array" | "json_group_object" | "->" | "->>" |
        "row_number" | "rank" | "dense_rank" | "percent_rank" | "cume_dist" | "ntile" | "lag" | "lead" | "first_value" | "last_value" | "nth_value" |
        "bm25" | "highlight" | "snippet" | "match" | "cjk_fts" | "cjk_contains")
}

/// SQLite 自身解析语句边界，拒绝第二条语句及未绑定参数。
pub(super) fn prepare<'a>(conn: &'a Connection, sql: &str) -> Result<Statement<'a>, ResearchError> {
    let first = first_word(sql);
    if !["SELECT", "WITH", "EXPLAIN", "PRAGMA"].iter().any(|word| first.eq_ignore_ascii_case(word)) {
        return Err(invalid("只允许单条 SELECT、非递归 WITH、只读 EXPLAIN 或表结构 PRAGMA"));
    }
    let mut batch = Batch::new(conn, sql);
    let stmt = batch.next()?.ok_or_else(|| invalid("SQL 不含查询语句"))?;
    if !matches!(batch.next(), Ok(None)) { return Err(invalid("仅允许一条 SQL 语句")); }
    if !stmt.readonly() || stmt.parameter_count() != 0 { return Err(invalid("拒绝写入语句或未绑定参数")); }
    Ok(stmt)
}

/// 跳过前导空白与注释提取 SQL 首词。
fn first_word(mut sql: &str) -> &str {
    loop {
        sql = sql.trim_start();
        if let Some(comment) = sql.strip_prefix("--") { sql = comment.split_once('\n').map_or("", |(_, rest)| rest); }
        else if let Some(comment) = sql.strip_prefix("/*") { sql = comment.split_once("*/").map_or("", |(_, rest)| rest); }
        else { return sql.split(|ch: char| !ch.is_ascii_alphabetic()).next().unwrap_or(""); }
    }
}

/// 拆分检索词并检查数量和长度预算。
fn keyword_terms(raw: &str) -> rusqlite::Result<Vec<&str>> {
    if raw.len() > 512 { return Err(function_error("检索词超出预算")); }
    let terms: Vec<_> = raw.split_whitespace().take(17).collect();
    if terms.is_empty() || terms.len() > 16 { return Err(function_error("检索词为空或超出预算")); }
    Ok(terms)
}

/// 构造 SQLite 自定义函数的输入错误。
fn function_error(message: &str) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(Box::new(std::io::Error::new(std::io::ErrorKind::InvalidInput, message)))
}

/// 现有 trigram 索引支持三字以上中文词，短词用字符匹配辅助筛选。
pub(super) fn register_text_functions(conn: &Connection, cancel: &CancelToken, deadline: Instant) -> Result<(), ResearchError> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    conn.create_scalar_function("cjk_fts", 1, flags, |ctx| {
        let raw = ctx.get::<String>(0)?;
        let terms = keyword_terms(&raw)?;
        if terms.iter().any(|term| term.chars().count() < 3) {
            return Err(function_error("trigram 短词请使用 cjk_contains 或 LIKE"));
        }
        Ok(terms.iter().map(|term| format!("\"{}\"", term.replace('"', "\"\""))).collect::<Vec<_>>().join(" AND "))
    })?;
    let token = cancel.clone();
    conn.create_scalar_function("cjk_contains", 2, flags, move |ctx| {
        if token.is_cancelled() || Instant::now() >= deadline { return Err(function_error("查询已取消或超时")); }
        let text = ctx.get::<Option<String>>(0)?.unwrap_or_default().to_lowercase();
        let raw = ctx.get::<String>(1)?.to_lowercase();
        Ok(keyword_terms(&raw)?.iter().all(|term| text.contains(term)))
    })?;
    Ok(())
}
