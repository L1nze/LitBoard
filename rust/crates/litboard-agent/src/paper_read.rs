//! 正式库及已存调研正文的精读窗口，共用本地读页逻辑。

#[path = "paper_document_source.rs"] mod paper_document_source;
#[path = "paper_page_window.rs"] mod paper_page_window;
use paper_document_source::{choose_attachment, open_source};
pub(crate) use paper_page_window::clip as clip_metadata;
use paper_page_window::{OUTPUT_CAP, char_cap, check_cancel, clip, numeric_arg, read_pages};
use crate::error::AgentError;
use crate::extra_tools::research_text_fetch::fetch_research_text;
use litboard_net::CancelToken;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_research::{LiveDiscoveryClient, SharedResearchDb, openalex_work_id};
use litboard_search::SharedFulltextStore;
use serde_json::{Value, json};

/// 精读本地正文，只有显式请求且已获宿主授权时才获取缺失的调研正文。
pub(crate) fn summarize(ws: &WorkspaceSnapshot, ft: Option<&SharedFulltextStore>, db: &SharedResearchDb, disc: &LiveDiscoveryClient, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    check_cancel(Some(cancel))?;
    let mut out = summarize_source(ws, ft, db, args, cancel)?;
    if args.get("fetch_fulltext").and_then(Value::as_bool) != Some(true) { return Ok(out); }
    let status = fetch_missing(disc, db, args, &out, cancel)?;
    if status["status"] == "cached" || status["status"] == "preserved" {
        out = summarize_source(ws, ft, db, args, cancel)?;
    }
    out["fetch"] = status;
    Ok(out)
}

/// 按显式请求从起点获取缺失调研正文并报告结果。
fn fetch_missing(disc: &LiveDiscoveryClient, db: &SharedResearchDb, args: &Value, out: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    if out["origin"] != "research" { return Ok(json!({"status":"not_performed","reason":"正式库附件仅本地读取"})); }
    let id = string_arg(args, &["workId", "work_id", "paperId", "paper_id"])
        .ok_or_else(|| AgentError::InvalidInput("缺少调研文献 ID".into()))?;
    if !disc.pdf_fetch_enabled() { return Ok(json!({"status":"not_performed","reason":"宿主未启用正文获取"})); }
    if out["source"] == "fulltext" { return Ok(json!({"status":"not_performed","reason":"已有缓存正文"})); }
    if out["offset"] != 0 || args.get("source").and_then(Value::as_str).is_some() {
        return Ok(json!({"status":"not_performed","reason":"请从起点发起正文获取，保持续读证据源一致"}));
    }
    match fetch_research_text(disc, db, id, cancel) {
        Ok(true) => Ok(json!({"status":"cached","reason":"已缓存 PDF 可提取文字，原文覆盖未知"})),
        Ok(false) => Ok(json!({"status":"preserved","reason":"未写入，缓存或题录身份已变化"})),
        Err(AgentError::UpstreamError(_)) => Ok(json!({"status":"failed","reason":"合法来源未提供可缓存 PDF 文字"})),
        Err(err) => Err(err),
    }
}

/// 按文献身份选择正式库附件或调研库正文。
fn summarize_source(ws: &WorkspaceSnapshot, ft: Option<&SharedFulltextStore>, db: &SharedResearchDb, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let paper_id = string_arg(args, &["paperId", "paper_id"]);
    let work_id = string_arg(args, &["workId", "work_id"]);
    if paper_id.is_some() && work_id.is_some() { return Err(AgentError::InvalidInput("请仅指定 paperId 或 workId".into())); }
    if let Some(id) = paper_id {
        if let Some(paper) = ws.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == id) {
            return read_library(paper, ft, args, true, Some(cancel));
        }
        // 兼容原摘要接口曾接受调研 ID 作为 paperId 的调用。
        if string_arg(args, &["attachmentId", "attachment_id"]).is_some() { return Err(AgentError::NotFound("未找到正式库文献".into())); }
        return read_research(db, id, args);
    }
    let id = work_id.ok_or_else(|| AgentError::InvalidInput("缺少 paperId 或 workId".into()))?;
    if string_arg(args, &["attachmentId", "attachment_id"]).is_some() { return Err(AgentError::InvalidInput("调研库正文使用 workId，无附件 ID".into())); }
    read_research(db, id, args)
}

/// 从同义参数中取首个字符串并过滤空值。
fn string_arg<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| args.get(k).and_then(Value::as_str)).map(str::trim).filter(|s| !s.is_empty())
}

/// 兼容现有索引读页入口，优先真实文档，缺失原文件时明确标注已存索引来源。
pub(crate) fn read_library(paper: &PaperSnapshot, ft: Option<&SharedFulltextStore>, args: &Value, summary: bool, cancel: Option<&CancelToken>) -> Result<Value, AgentError> {
    check_cancel(cancel)?;
    let explicit = string_arg(args, &["attachmentId", "attachment_id"]);
    if args.get("attachmentId").or_else(|| args.get("attachment_id")).is_some_and(|v| !v.is_string() && !v.is_null()) {
        return Err(AgentError::InvalidInput("attachmentId 必须为字符串".into()));
    }
    let att = choose_attachment(paper, explicit, !summary)?;
    let mut meta = library_meta(paper, &att.id, summary);
    match open_source(paper, &att, ft, !summary) {
        Ok(source) => {
            check_source_hint(args, "fulltext")?;
            meta["source"] = json!("fulltext");
            meta["method"] = json!(source.method);
            meta["indexed"] = json!(!source.verified);
            meta["verified_attachment"] = json!(source.verified);
            read_pages(&source, args, &meta, summary, cancel)
        }
        Err(reason) => {
            check_source_hint(args, "abstract")?;
            meta["indexed"] = json!(false);
            meta["message"] = json!(reason);
            abstract_fallback(meta, &paper.abstract_text, args, summary)
        }
    }
}

/// 构造有界题录及与附件匹配的批注等精读元数据。
fn library_meta(paper: &PaperSnapshot, attachment: &str, summary: bool) -> Value {
    let mut meta = json!({"origin":"library", "paperId": paper.id.as_str(), "attachmentId": attachment,
        "title":clip(&paper.title, 400), "authors":paper.authors.iter().take(8).map(|a|clip(a,100)).collect::<Vec<_>>(),
        "year":paper.year, "venue":clip(&paper.venue,200), "doi":clip(&paper.doi,160), "abstract":clip(&paper.abstract_text,1000)});
    if summary {
        meta["notes"] = json!(clip(&paper.notes,400));
        meta["tags"] = json!(paper.tags.iter().take(8).map(|s| clip(s,60)).collect::<Vec<_>>());
        meta["annotations"] = json!(paper.pdf_annotations.iter().filter(|a| a.attachment_id == attachment || a.attachment_id.is_empty() && is_primary(paper, attachment)).take(8)
            .map(|a|json!({"page":a.position.page_index.map(|i| i+1),"kind":clip(&a.kind,32),"text":clip(&a.text,120),"comment":clip(&a.comment,120)})).collect::<Vec<_>>());
        meta["task_prompt"] = json!("按返回的真实正文和 nextCall 续读；注明实际阅读范围及缺失证据，不把摘要或未核对的图表当成全文证据。");
    }
    meta
}

/// 判断指定附件是否为自动选择的主附件。
fn is_primary(paper: &PaperSnapshot, attachment: &str) -> bool {
    choose_attachment(paper, None, false).is_ok_and(|a| a.id == attachment)
}

/// 校验续读请求与当前证据来源是否一致。
fn check_source_hint(args: &Value, actual: &str) -> Result<(), AgentError> {
    if args.get("source").and_then(Value::as_str).is_some_and(|source| source != actual) {
        return Err(AgentError::InvalidInput("续读证据源已变化，请从头读取当前正文或摘要".into()));
    }
    Ok(())
}

/// 已存调研正文只按字符窗口查询；OpenAlex 短 ID 和原生 workId 均可用。
fn read_research(db: &SharedResearchDb, requested: &str, args: &Value) -> Result<Value, AgentError> {
    let normalized = openalex_work_id(requested);
    let id = if normalized.is_empty() { requested } else { &normalized };
    let offset = numeric_arg(args, &["offset", "fromChar"])?.unwrap_or(0);
    let cap = char_cap(args, 8000)?;
    let (work, window) = db.with_db(|d| -> Result<_, litboard_research::ResearchError> {
        let mut rows = d.get_works(&[id.to_owned()])?;
        let Some(work) = rows.pop() else { return Ok(None) };
        let window = d.get_fulltext_window(&work.id, offset, cap)?;
        Ok(Some((work, window)))
    }).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?.ok_or_else(|| AgentError::NotFound(format!("调研文献不存在：{id}")))?;
    let meta = json!({"origin":"research", "workId":work.id,"work_id":work.id,"title":clip(&work.title,400),
        "authors":work.authors.iter().take(8).map(|a|clip(&a.name,100)).collect::<Vec<_>>(),"year":work.year,
        "venue":clip(&work.source_name,200),"doi":clip(&work.doi,160),"abstract":clip(&work.abstract_text,1000)});
    if let Some(win) = window.filter(|w| w.char_total > 0) {
        check_source_hint(args, "fulltext")?;
        if offset > win.char_total { return Err(AgentError::InvalidInput("offset 超出已存正文长度".into())); }
        let text = if offset == win.char_total { String::new() } else { win.text.chars().take(cap).collect() };
        return fit_text_window(meta, text, offset, win.char_total, false, true);
    }
    check_source_hint(args, "abstract")?;
    abstract_fallback(meta, &work.abstract_text, args, true)
}

/// 正文不可用时按字符读取摘要并校验旧游标。
fn abstract_fallback(mut meta: Value, abstract_text: &str, args: &Value, summary: bool) -> Result<Value, AgentError> {
    let offset = numeric_arg(args, &["offset", "fromChar"])?.unwrap_or(0);
    let from = numeric_arg(args, &["from", "fromPage"])?.unwrap_or(1);
    // 正文续读期间丢失原文件时，不能把页内游标误用为摘要游标。
    let page_offset = numeric_arg(args, &["fromChar"])?.unwrap_or(0);
    if from > 1 || meta.get("paperId").is_some() && page_offset > 0 {
        meta["message"] = json!("原正文续读位置已不可用，请核对附件后重新开始");
        return fit_text_window(meta, String::new(), 0, 0, false, summary);
    }
    let total = if abstract_text.trim().is_empty() { 0 } else { abstract_text.chars().count() };
    if offset > total { return Err(AgentError::InvalidInput("offset 超出摘要长度".into())); }
    let cap = char_cap(args, if summary { 8000 } else { 3500 })?;
    let text = if total == 0 { String::new() } else { abstract_text.chars().skip(offset).take(cap).collect() };
    fit_text_window(meta, text, offset, total, !abstract_text.trim().is_empty(), summary)
}

/// 调整文本窗口大小直至回执符合输出预算。
fn fit_text_window(meta: Value, mut text: String, offset: usize, total: usize, abstract_only: bool, summary: bool) -> Result<Value, AgentError> {
    loop {
        let out = text_payload(&meta, &text, offset, total, abstract_only, summary);
        let size = out.to_string().chars().count();
        if size <= OUTPUT_CAP { return Ok(out); }
        let len = text.chars().count();
        if len <= 1 { return Err(AgentError::BudgetExceeded("正文窗口元数据超过结果预算".into())); }
        text = text.chars().take(len.saturating_sub((size - OUTPUT_CAP).div_ceil(2).max(1)).max(1)).collect();
    }
}

/// 生成文本窗口、来源、覆盖及续读回执。
fn text_payload(meta: &Value, text: &str, offset: usize, total: usize, abstract_only: bool, summary: bool) -> Value {
    let end = offset + text.chars().count();
    let complete = total > 0 && end == total;
    let next = (end < total && end > offset).then_some(end);
    let source = if total == 0 { "none" } else if abstract_only { "abstract" } else { "fulltext" };
    let mut out = meta.clone();
    out["source"] = json!(source); out["abstract_only"] = json!(abstract_only);
    out["offset"] = json!(offset); out["end_offset"] = json!(end); out["total_chars"] = json!(total);
    out["next_offset"] = json!(next); out["nextFromChar"] = json!(next);
    out["text"] = json!(text); out["charTotal"] = json!(total);
    out["fulltextExcerpt"] = json!(if abstract_only { "" } else { text });
    if !summary { out["fallbackText"] = json!(text); }
    out["complete"] = json!(complete); out["truncated"] = json!(end < total); out["end_of_source"] = json!(end == total);
    // 调研缓存仅保证已存文字的连续阅读，无法确认物理原文的页覆盖。
    out["full_text_read_in_call"] = json!(false);
    out["coverage_note"] = json!(match source {
        "fulltext" => "Unicode 字符偏移基于已存正文。complete 仅表示到达缓存末尾；PDF 提取可能缺页、缺图表或因 400 页/40 万字符上限截断，原文覆盖未知。",
        "abstract" => "abstract_only：只有摘要，complete 仅表示读完摘要，不能据此声称已读全文。",
        _ => "无可读取正文或摘要证据，不能据此梳理全文。",
    });
    out["coverageNote"] = out["coverage_note"].clone();
    if let Some(next) = next {
        out["nextCall"] = if meta.get("paperId").is_some() { json!({"paperId":meta["paperId"],"attachmentId":meta["attachmentId"],"offset":next,"source":source}) }
            else { json!({"workId":meta["workId"],"offset":next,"source":source}) };
    }
    out
}
