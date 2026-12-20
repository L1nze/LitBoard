//! 本地文献库只读与写入类工具执行器：基于 `WorkspaceSnapshot` 与 `SharedFulltextStore`。
//! 只读工具直接查询并返回 JSON，写入工具一律走 `ToolRegistry` 产出 `CommandEnvelope`。

pub use crate::local_tools_schema::local_tool_definitions;

use crate::error::AgentError;
use crate::tools::ToolRegistry;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_search::{DEFAULT_RANGE_CAP_CHARS, FulltextRangeOptions, SharedFulltextStore};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 基于当前工作区快照与可选全文存储构造完整本地工具注册表。
pub fn build_local_tool_registry(
    ws: Arc<WorkspaceSnapshot>,
    fulltext: Option<Arc<SharedFulltextStore>>,
) -> ToolRegistry {
    let mut reg = ToolRegistry::with_defaults();
    let ws_search = Arc::clone(&ws);
    reg.register_read_tool("search_library", "检索本地文献库", false, false, move |args, _| {
        handle_search_library(&ws_search, args)
    });
    let ws_detail = Arc::clone(&ws);
    reg.register_read_tool("get_paper_detail", "获取文献完整详情", false, false, move |args, _| {
        handle_get_paper_detail(&ws_detail, args)
    });
    let ws_ft = Arc::clone(&ws);
    reg.register_read_tool("read_paper_fulltext", "分页续读文献全文", false, false, move |args, _| {
        handle_read_fulltext(&ws_ft, fulltext.as_deref(), args)
    });
    let ws_meta = Arc::clone(&ws);
    reg.register_read_tool("list_folders_and_tags", "列出目录与标签", false, false, move |_, _| {
        handle_list_folders_and_tags(&ws_meta)
    });
    reg.register_write_command("update_paper_tags", "更新文献标签", "library:update-paper-tags", true);
    reg.register_write_command("append_paper_note", "追加文献阅读笔记", "library:append-paper-note", true);
    reg.register_write_command("set_paper_status", "修改文献阅读状态", "library:set-paper-status", true);
    reg
}

/// 执行只读检索：按关键词、标签、状态和年份筛选活跃文献。
fn handle_search_library(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let q = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let tag = args.get("tag").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let status = args.get("status").and_then(Value::as_str).unwrap_or("").trim();
    let year = args.get("year").and_then(Value::as_i64);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 30) as usize;

    let mut matches = Vec::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        if !matches_paper_filter(p, &q, &tag, status, year) {
            continue;
        }
        let abs_snip: String = p.abstract_text.chars().take(200).collect();
        matches.push(json!({
            "paperId": p.id.as_str(), "citekey": p.key, "title": p.title,
            "authors": p.authors, "year": p.year, "venue": p.venue,
            "status": p.status, "tags": p.tags, "doi": p.doi, "abstractSnippet": abs_snip
        }));
        if matches.len() >= limit {
            break;
        }
    }
    Ok(json!({ "totalReturned": matches.len(), "papers": matches }))
}

/// 判断单篇文献是否命中检索条件。
fn matches_paper_filter(p: &PaperSnapshot, q: &str, tag: &str, status: &str, year: Option<i64>) -> bool {
    if !status.is_empty() && p.status != status {
        return false;
    }
    if let Some(y) = year
        && p.year != Some(y)
    {
        return false;
    }
    if !tag.is_empty() && !p.tags.iter().any(|t| t.to_ascii_lowercase() == tag) {
        return false;
    }
    if q.is_empty() {
        return true;
    }
    p.title.to_ascii_lowercase().contains(q)
        || p.abstract_text.to_ascii_lowercase().contains(q)
        || p.venue.to_ascii_lowercase().contains(q)
        || p.doi.to_ascii_lowercase().contains(q)
        || p.authors.iter().any(|a| a.to_ascii_lowercase().contains(q))
        || p.tags.iter().any(|t| t.to_ascii_lowercase().contains(q))
}

/// 读取单篇文献完整元数据、批注与关联独立笔记。
fn handle_get_paper_detail(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let pid = required_paper_id(args)?;
    let p = ws
        .papers
        .iter()
        .find(|p| p.id.as_str() == pid && p.deleted_at.is_none())
        .ok_or_else(|| AgentError::NotFound(format!("未找到文献：{pid}")))?;
    let notes: Vec<Value> = ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == pid)
        .map(|n| json!({ "id": n.id, "title": n.title, "content": n.content })).collect();
    let attachments: Vec<Value> = p.attachments.iter()
        .map(|a| json!({ "id": a.id.as_str(), "kind": a.kind, "fileName": a.file_name, "hasLocal": !a.path.is_empty() })).collect();
    let annotations: Vec<Value> = p.pdf_annotations.iter().take(40)
        .map(|a| json!({ "id": a.id.as_str(), "kind": a.kind, "page": a.position.page_index, "text": a.text, "comment": a.comment })).collect();
    Ok(json!({
        "paperId": p.id.as_str(), "citekey": p.key, "title": p.title, "authors": p.authors,
        "year": p.year, "venue": p.venue, "doi": p.doi, "status": p.status, "rating": p.rating,
        "tags": p.tags, "folderIds": p.folder_ids, "abstract": p.abstract_text,
        "notes": p.notes, "standaloneNotes": notes, "attachments": attachments, "annotations": annotations
    }))
}

/// 按页码与 `fromChar` 偏移读取文献全文切片（优先 `SharedFulltextStore`，无索引时返回可读回退）。
fn handle_read_fulltext(
    ws: &WorkspaceSnapshot,
    fulltext: Option<&SharedFulltextStore>,
    args: &Value,
) -> Result<Value, AgentError> {
    let pid = required_paper_id(args)?;
    let from = args.get("fromPage").or_else(|| args.get("from")).and_then(Value::as_u64).unwrap_or(1) as usize;
    let to = args.get("toPage").or_else(|| args.get("to")).and_then(Value::as_u64).unwrap_or(from as u64) as usize;
    let from_char = args.get("fromChar").and_then(Value::as_u64).unwrap_or(0) as usize;
    let cap = args.get("capChars").and_then(Value::as_u64).unwrap_or(DEFAULT_RANGE_CAP_CHARS as u64) as usize;
    let opts = FulltextRangeOptions { from, to, cap_chars: cap, from_char, legacy_fallback: true };
    if let Some(store) = fulltext {
        for att_id in attachment_candidates(ws, pid, args.get("attachmentId").and_then(Value::as_str)) {
            if let Ok(Some(range)) = store.with_store(|s| s.get_range(pid, &att_id, opts)) {
                return Ok(serde_json::to_value(range).unwrap_or_else(|_| json!({})));
            }
        }
    }
    let fallback = ws.papers.iter().find(|p| p.id.as_str() == pid)
        .map(|p| format!("{}\n\n{}\n\n{}", p.title, p.abstract_text, p.notes)).unwrap_or_default();
    Ok(json!({
        "paperId": pid, "indexed": false, "message": "该文献尚未建立全文索引，已返回元数据摘要",
        "fallbackText": fallback.chars().skip(from_char).take(cap).collect::<String>()
    }))
}

/// 生成待尝试的 `attachmentId` 候选列表（显式参数 -> 文献附件 -> 合成默认 ID -> 空串）。
fn attachment_candidates(ws: &WorkspaceSnapshot, pid: &str, explicit: Option<&str>) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(id) = explicit.filter(|s| !s.trim().is_empty()) {
        list.push(id.trim().to_string());
    }
    if let Some(paper) = ws.papers.iter().find(|p| p.id.as_str() == pid) {
        for att in &paper.attachments {
            if !list.iter().any(|x| x == att.id.as_str()) {
                list.push(att.id.as_str().to_string());
            }
        }
    }
    let synth = format!("att_{pid}");
    if !list.contains(&synth) {
        list.push(synth);
    }
    if !list.iter().any(|s| s.is_empty()) {
        list.push(String::new());
    }
    list
}

/// 列出全部活跃目录节点与标签计数。
fn handle_list_folders_and_tags(ws: &WorkspaceSnapshot) -> Result<Value, AgentError> {
    let mut folder_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tag_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for fid in &p.folder_ids {
            *folder_counts.entry(fid.as_str()).or_default() += 1;
        }
        for tag in &p.tags {
            *tag_counts.entry(tag.as_str()).or_default() += 1;
        }
    }
    let folders: Vec<Value> = ws
        .folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .map(|f| json!({
            "id": f.id, "name": f.name, "parentId": f.parent_id,
            "paperCount": folder_counts.get(f.id.as_str()).copied().unwrap_or(0)
        }))
        .collect();
    let tags: Vec<Value> = tag_counts.into_iter().map(|(name, count)| json!({ "name": name, "count": count })).collect();
    Ok(json!({ "folders": folders, "tags": tags }))
}

/// 从工具参数中提取必填的 `paperId`（兼容 `paper_id` / `id` 别名）。
fn required_paper_id(args: &Value) -> Result<&str, AgentError> {
    args.get("paperId")
        .or_else(|| args.get("paper_id"))
        .or_else(|| args.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 paperId".into()))
}
