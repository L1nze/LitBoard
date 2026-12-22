//! 逐目录查找可访问的文件，并分页返回路径或正文命中。

use super::paths::{Target, display_path, is_hidden, safe_type, sensitive_name, valid_name};
use super::{FileToolRoots, invalid, number, optional, text};
use crate::{AgentError, PermissionMode, ToolExecutionContext};
use litboard_search::FilePattern;
use serde_json::{Value, json};
use std::fs::{self, DirEntry, Metadata, ReadDir};
use std::path::Path;
use std::time::{Duration, Instant};

const ENTRY_LIMIT: usize = 20_000;
const PAGE_ENTRIES: usize = 32;
const SEARCH_CHARS: usize = 9_000;

struct Query {
    glob: Option<FilePattern>,
    path_glob: bool,
    content: Option<FilePattern>,
    limit: usize,
}

struct Matches {
    hits: Vec<Value>,
    chars_left: usize,
    truncated: bool,
    partial: bool,
}

impl Query {
    /// 校验并编译搜索参数。
    fn parse(args: &Value) -> Result<Self, AgentError> {
        let glob = pattern_arg(args, "glob", 256)?.map(|g| g.replace('\\', "/"));
        let content = pattern_arg(args, "pattern", 2048)?;
        if glob.is_none() && content.is_none() { return Err(invalid("请提供 glob 或 pattern")); }
        let limit = number(args, "limit", 40)?;
        if !(1..=100).contains(&limit) { return Err(invalid("limit 必须在 1 到 100 之间")); }
        let ignore_case = args.get("ignoreCase").and_then(Value::as_bool).unwrap_or(false);
        let literal = args.get("literal").and_then(Value::as_bool).unwrap_or(false);
        Ok(Self {
            path_glob: glob.as_ref().is_some_and(|g| g.contains('/')),
            glob: glob.map(|g| FilePattern::glob(&g, cfg!(windows) || ignore_case))
                .transpose().map_err(invalid)?,
            content: content.map(|p| FilePattern::content(p, literal, ignore_case))
                .transpose().map_err(invalid)?,
            limit,
        })
    }

    /// 按路径或文件名匹配通配符。
    fn accepts(&self, relative: &str) -> bool {
        let candidate = if self.path_glob { relative } else { relative.rsplit('/').next().unwrap_or(relative) };
        self.glob.as_ref().is_none_or(|g| g.find(candidate).is_some())
    }
}

impl Matches {
    /// 记录命中并限制返回长度。
    fn add(&mut self, hit: Value, limit: usize) {
        let cost = hit.to_string().chars().count() + 1;
        if self.hits.len() == limit || cost > self.chars_left {
            self.truncated = true;
        } else {
            self.chars_left -= cost;
            self.hits.push(hit);
        }
    }
}

/// 搜索一个目录树或指定文件。
pub(super) fn run(
    target: Target, args: &Value, roots: &FileToolRoots, ctx: &ToolExecutionContext<'_>, approved_root: bool,
) -> Result<Value, AgentError> {
    let query = Query::parse(args)?;
    let mut result = Matches { hits: Vec::new(), chars_left: SEARCH_CHARS, truncated: false, partial: false };
    let path = &target.path;
    let meta = target.metadata.as_ref().ok_or_else(|| AgentError::NotFound(display_path(path)))?;
    let root = if meta.is_dir() {
        let allow = |p: &Path, m: &Metadata| {
            ctx.permission_mode == PermissionMode::Full || if approved_root {
                roots.can_descend(p, path)
                    && !p.file_name().and_then(|n| n.to_str()).is_some_and(sensitive_name)
            } else {
                !roots.sensitive_path(p, is_hidden(m))
            }
        };
        walk(path, &query, ctx, allow, &mut result)?;
        path
    } else {
        match_file(path, target.name(), meta, &query, &mut result, true)?;
        path.parent().unwrap_or(path)
    };
    Ok(json!({ "ok": true, "root": display_path(root), "matches": result.hits,
        "truncated": result.truncated, "partial": result.partial }))
}

/// 遍历目录并尊重取消与搜索上限。
fn walk(
    root: &Path, query: &Query, ctx: &ToolExecutionContext<'_>,
    allow: impl Fn(&Path, &Metadata) -> bool, result: &mut Matches,
) -> Result<(), AgentError> {
    let mut dirs = vec![checked_dir(root)?];
    let start = Instant::now();
    let mut visited = 0;
    while let Some(entry) = next_entry(&mut dirs) {
        ctx.cancel.check()?;
        visited += 1;
        if visited > ENTRY_LIMIT || start.elapsed() > Duration::from_secs(20) {
            result.partial = true;
            break;
        }
        let Ok(entry) = entry else { result.partial = true; continue; };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { result.partial = true; continue; };
        if skip_entry(&entry, &meta) || !allow(&path, &meta) { continue; }
        if meta.is_dir() {
            match checked_dir(&path) { Ok(dir) => dirs.push(dir), Err(_) => result.partial = true }
        } else if let Ok(relative) = path.strip_prefix(root) {
            match_file(&path, &relative.to_string_lossy().replace('\\', "/"), &meta, query, result, false)?;
        }
        if result.truncated { break; }
    }
    Ok(())
}

/// 迭代目录栈中的下一条记录。
fn next_entry(dirs: &mut Vec<ReadDir>) -> Option<std::io::Result<DirEntry>> {
    while let Some(dir) = dirs.last_mut() {
        if let Some(next) = dir.next() { return Some(next); }
        dirs.pop();
    }
    None
}

/// 枚举前复查目录路径和类型。
fn checked_dir(path: &Path) -> Result<ReadDir, AgentError> {
    let target = Target::inspect(path)?;
    if !target.directory() { return Err(invalid("目录已变更")); }
    Ok(fs::read_dir(target.path)?)
}

/// 跳过常见生成目录、隐藏项和链接。
fn skip_entry(entry: &DirEntry, meta: &Metadata) -> bool {
    let name = entry.file_name();
    let Some(name) = name.to_str() else { return true; };
    !valid_name(name) || name.starts_with('.') || is_hidden(meta) || !safe_type(meta)
        || meta.is_dir() && matches!(name.to_ascii_lowercase().as_str(), "node_modules" | "target")
}

/// 收集文件名或逐行正文命中。
fn match_file(
    path: &Path, relative: &str, meta: &Metadata, query: &Query, result: &mut Matches, explicit: bool,
) -> Result<(), AgentError> {
    if !query.accepts(relative) { return Ok(()); }
    let Some(pattern) = &query.content else {
        result.add(json!({ "path": relative }), query.limit);
        return Ok(());
    };
    if meta.len() > text::MAX_BYTES { return Ok(()); }
    let content = match text::load(path) {
        Ok(content) => content,
        Err(err) if explicit => return Err(err),
        Err(_) => { result.partial = true; return Ok(()); }
    };
    let mut offset = 0;
    for (index, line) in content.split_inclusive('\n').enumerate() {
        if let Some(at) = pattern.find(line.trim_end_matches(['\r', '\n'])) {
            let column = line[..at].chars().count();
            let snippet: String = line.trim_end_matches(['\r', '\n']).chars()
                .skip(column.saturating_sub(48)).take(160).collect();
            result.add(json!({ "path": relative, "line": index + 1,
                "offset": offset + column, "snippet": snippet }), query.limit);
            if result.truncated { break; }
        }
        offset += line.chars().count();
    }
    Ok(())
}

/// 按稳定顺序分页列出可见目录项。
pub(super) fn list_directory(
    path: &Path, offset: usize, roots: &FileToolRoots, mode: PermissionMode, approved_root: bool,
) -> Result<Value, AgentError> {
    let mut entries = Vec::new();
    for entry in checked_dir(path)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if skip_entry(&entry, &meta) { continue; }
        let name = entry.file_name().to_string_lossy().into_owned();
        if mode != PermissionMode::Full && (sensitive_name(&name)
            || if approved_root { !roots.can_descend(&entry.path(), path) }
                else { roots.sensitive_path(&entry.path(), is_hidden(&meta)) }) { continue; }
        entries.push((name, meta.is_dir()));
    }
    entries.sort_unstable();
    let more = entries.len().saturating_sub(offset) > PAGE_ENTRIES;
    let page: Vec<_> = entries.into_iter().skip(offset).take(PAGE_ENTRIES)
        .map(|(name, directory)| json!({ "name": name, "directory": directory })).collect();
    Ok(json!({
        "ok": true, "path": display_path(path), "entries": page, "offset": offset,
        "nextOffset": more.then(|| offset + PAGE_ENTRIES), "truncated": more,
    }))
}

/// 读取限量单行模式。
fn pattern_arg<'a>(args: &'a Value, key: &str, max: usize) -> Result<Option<&'a str>, AgentError> {
    let Some(value) = optional(args, key)? else { return Ok(None); };
    if value.is_empty() || value.chars().count() > max || value.contains(['\0', '\r', '\n']) {
        return Err(invalid(format!("{key} 必须是非空单行，最多 {max} 字符")));
    }
    Ok(Some(value))
}
