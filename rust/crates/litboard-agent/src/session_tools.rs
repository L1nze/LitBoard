//! 会话附件只读检索与分页续读工具（`list_session_files` / `search_session_file` / `read_session_file`）。

use crate::error::AgentError;
use crate::session_fs::resolve_safe_attachment_path;
use crate::session_store::SessionStore;
use crate::tools::ToolRegistry;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

/// 单次读取默认字符上限。
const DEFAULT_FILE_CAP: usize = 3500;

/// 注册会话附件只读工具集（全部经 `resolve_safe_attachment_path` 防路径穿越）。
pub fn register_session_file_tools(reg: &mut ToolRegistry, store: SessionStore) {
    let s1 = store.clone();
    reg.register_read_tool("list_session_files", "列出当前会话附件", false, false, move |_, sid| {
        handle_list_files(&s1, sid)
    });
    let s2 = store.clone();
    reg.register_read_tool("search_session_file", "检索会话附件关键词", false, false, move |args, sid| {
        handle_search_file(&s2, sid, args)
    });
    reg.register_read_tool("read_session_file", "分页续读会话附件文本", false, false, move |args, sid| {
        handle_read_file(&store, sid, args)
    });
}

/// 列出当前会话在 `session.json` 中登记的全部附件。
fn handle_list_files(store: &SessionStore, session_id: &str) -> Result<Value, AgentError> {
    let doc = store.read(session_id)?;
    let files: Vec<Value> = doc.attachments.iter().map(|a| {
        json!({
            "id": a.id, "name": a.name, "relPath": a.rel_path,
            "label": a.label, "mime": a.mime, "size": a.size, "addedAt": a.added_at
        })
    }).collect();
    Ok(json!({ "count": files.len(), "files": files }))
}

/// 在指定会话附件中按关键词执行大小写无关逐行搜索。
fn handle_search_file(store: &SessionStore, session_id: &str, args: &Value) -> Result<Value, AgentError> {
    let file = required_file_arg(args)?;
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    let path = resolve_attachment_abs(store, session_id, file)?;
    let text = read_utf8_text(&path)?;
    let q_lower = query.to_ascii_lowercase();
    let mut hits = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if line.to_ascii_lowercase().contains(&q_lower) {
            hits.push(json!({ "line": idx + 1, "text": line.chars().take(240).collect::<String>() }));
            if hits.len() >= 20 {
                break;
            }
        }
    }
    Ok(json!({ "file": file, "query": query, "hitCount": hits.len(), "hits": hits }))
}

/// 按 `fromChar` 与 `capChars` 分页续读指定会话附件正文。
fn handle_read_file(store: &SessionStore, session_id: &str, args: &Value) -> Result<Value, AgentError> {
    let file = required_file_arg(args)?;
    let from_char = args.get("fromChar").and_then(Value::as_u64).unwrap_or(0) as usize;
    let cap = args.get("capChars").and_then(Value::as_u64).unwrap_or(DEFAULT_FILE_CAP as u64).clamp(200, 12_000) as usize;
    let path = resolve_attachment_abs(store, session_id, file)?;
    let text = read_utf8_text(&path)?;
    let total = text.chars().count();
    let slice: String = text.chars().skip(from_char).take(cap).collect();
    let next = (from_char + slice.chars().count() < total).then_some(from_char + slice.chars().count());
    Ok(json!({
        "file": file, "charOffset": from_char, "charTotal": total,
        "truncated": next.is_some(), "nextFromChar": next, "text": slice
    }))
}

/// 定位并安全校验会话附件的磁盘绝对路径。
fn resolve_attachment_abs(store: &SessionStore, session_id: &str, file: &str) -> Result<PathBuf, AgentError> {
    let entry = store.find_entry(session_id)?;
    let session_dir = store.sessions_root().join(&entry.dir);
    let abs = resolve_safe_attachment_path(&session_dir, file)?;
    if !abs.is_file() {
        return Err(AgentError::NotFound(format!("会话附件不存在：{file}")));
    }
    Ok(abs)
}

/// 读取 UTF-8 文本附件（二进制图片/PDF 给出明确提示）。
fn read_utf8_text(path: &PathBuf) -> Result<String, AgentError> {
    let bytes = fs::read(path)?;
    if bytes.starts_with(b"%PDF-") || bytes.starts_with(&[0x89, b'P', b'N', b'G']) || bytes.starts_with(&[0xFF, 0xD8]) {
        return Err(AgentError::InvalidInput("该附件为二进制图片或 PDF，请直接查看多模态预览或使用全文工具".into()));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// 提取必填 `file` / `name` / `relPath` 参数。
fn required_file_arg(args: &Value) -> Result<&str, AgentError> {
    args.get("file")
        .or_else(|| args.get("relPath"))
        .or_else(|| args.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 file".into()))
}
