//! 本地文献库只读与写入类工具执行器：基于 `WorkspaceSnapshot` 与 `SharedFulltextStore`。
//! 只读工具直接查询并返回 JSON，写入工具一律走 `ToolRegistry` 产出 `CommandEnvelope`。

#[path = "paper_read.rs"]
pub(crate) mod paper_read;

pub use crate::local_tools_schema::local_tool_definitions;

use crate::error::AgentError;
use crate::tools::ToolRegistry;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_search::SharedFulltextStore;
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
    register_legacy_reads(&mut reg, &ws, fulltext.clone());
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

/// 旧版工具名和现有工具名共享文献身份校验与正文读取。
fn register_legacy_reads(reg: &mut ToolRegistry, ws: &Arc<WorkspaceSnapshot>, fulltext: Option<Arc<SharedFulltextStore>>) {
    let ws_meta = Arc::clone(ws);
    reg.register_read_tool("get_paper", "获取文献元数据与附件清单", false, false, move |args, _| handle_get_paper(&ws_meta, args));
    let ws_pages = Arc::clone(ws);
    reg.register_read_tool("read_pdf_pages", "按物理页/章节续读正文", false, false, move |args, _| handle_read_fulltext(&ws_pages, fulltext.as_deref(), args));
}

/// 执行只读检索：按关键词、标签、状态和年份筛选活跃文献。
fn handle_search_library(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let q = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let tag = args.get("tag").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let status = args.get("status").and_then(Value::as_str).unwrap_or("").trim();
    let year = args.get("year").and_then(Value::as_i64);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 30) as usize;

    let folder = args["folder"].as_str().unwrap_or("").trim();
    let folder_id = match search_folder(ws, folder) {
        Ok(id) => id,
        Err(error) => return Ok(json!({"error":error,"knownFolders":ws.folders.iter().filter(|f| f.deleted_at.is_none()).take(30).map(|f| &f.name).collect::<Vec<_>>() })),
    };
    let mut matches = Vec::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        if folder_id.is_some_and(|id| !p.folder_ids.iter().any(|f| f == id))
            || !matches_paper_filter(p, &q, &tag, status, year) {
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

/// 通过目录 ID 或唯一名称解析检索范围。
fn search_folder<'a>(ws: &'a WorkspaceSnapshot, folder: &str) -> Result<Option<&'a str>, String> {
    if folder.is_empty() { return Ok(None); }
    let active = ws.folders.iter().filter(|f| f.deleted_at.is_none());
    if let Some(f) = active.clone().find(|f| f.id == folder) { return Ok(Some(&f.id)); }
    let mut names = active.filter(|f| f.name == folder);
    let Some(f) = names.next() else { return Err(format!("文件夹不存在：{folder}")); };
    if names.next().is_some() { return Err(format!("文件夹名称不唯一，请提供目录 ID：{folder}")); }
    Ok(Some(&f.id))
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
    let p = find_paper(ws, args)?;
    let pid = p.id.as_str();
    let notes: Vec<Value> = ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == pid)
        .map(|n| json!({ "id": n.id, "title": n.title, "content": n.content })).collect();
    let attachments: Vec<Value> = p.attachments.iter()
        .map(|a| json!({ "id": a.id.as_str(), "kind": a.kind, "fileName": a.file_name, "hasLocal": !a.path.is_empty() })).collect();
    let annotations: Vec<Value> = p.pdf_annotations.iter().take(40)
        .map(|a| crate::research_tools::research_page_tools::annotation_json(p, a)).collect();
    Ok(json!({
        "paperId": p.id.as_str(), "id": p.id.as_str(), "lastReadAt": p.last_read_at, "citekey": p.key, "title": p.title, "authors": p.authors,
        "year": p.year, "venue": p.venue, "doi": p.doi, "status": p.status, "rating": p.rating,
        "tags": p.tags, "folderIds": p.folder_ids, "abstract": p.abstract_text,
        "notes": p.notes, "standaloneNotes": notes, "attachments": attachments, "annotations": annotations,
        "annotationTotal":p.pdf_annotations.len(), "annotationsTruncated":p.pdf_annotations.len()>annotations.len(),
        "annotationsNextOffset":(p.pdf_annotations.len()>annotations.len()).then_some(annotations.len())
    }))
}

/// 旧版元数据入口提供有限附件清单及阅读时间。
fn handle_get_paper(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let p = find_paper(ws, args)?;
    let clip = paper_read::clip_metadata;
    let mut attachments: Vec<_> = p.attachments.iter().take(20).map(|a| json!({"id":a.id.as_str(),"kind":clip(&a.kind,32),"fileName":clip(&a.file_name,160)})).collect();
    if attachments.is_empty() && !p.pdf_path.trim().is_empty() {
        attachments.push(json!({"id":format!("att_{}",p.id.as_str()),"kind":"pdf","fileName":clip(&p.pdf_file_name,160)}));
    }
    let mut out = json!({"paperId":p.id.as_str(),"id":p.id.as_str(),"title":clip(&p.title,400),"year":p.year,
        "authors":p.authors.iter().take(10).map(|s|clip(s,100)).collect::<Vec<_>>(),"venue":clip(&p.venue,200),"doi":clip(&p.doi,160),
        "tags":p.tags.iter().take(10).map(|s|clip(s,60)).collect::<Vec<_>>(),"lastReadAt":p.last_read_at,
        "abstract":clip(&p.abstract_text,2000),"attachments":attachments,"attachmentTotal":p.attachments.len().max(attachments.len())});
    while out.to_string().chars().count() > 11_000 {
        if out["attachments"].as_array_mut().and_then(Vec::pop).is_none() {
            return Err(AgentError::BudgetExceeded("文献标识超过工具结果预算".into()));
        }
    }
    Ok(out)
}

/// 按文献 ID 查找正式库未删除文献。
fn find_paper<'a>(ws: &'a WorkspaceSnapshot, args: &Value) -> Result<&'a PaperSnapshot, AgentError> {
    let id = required_paper_id(args)?;
    ws.papers.iter().find(|p| p.id.as_str() == id && p.deleted_at.is_none())
        .ok_or_else(|| AgentError::NotFound(format!("未找到文献：{id}")))
}

/// 按页码和字符游标读取真实正文，并兼容旧索引读取。
fn handle_read_fulltext(ws: &WorkspaceSnapshot, fulltext: Option<&SharedFulltextStore>, args: &Value) -> Result<Value, AgentError> {
    paper_read::read_library(find_paper(ws, args)?, fulltext, args, false, None)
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
