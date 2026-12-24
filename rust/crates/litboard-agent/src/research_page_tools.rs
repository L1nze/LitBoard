//! AI 全文命中与批注输出，统一为一基页码及可续取的 JSON。

use crate::AgentError;
use litboard_protocol::{AnnotationSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_search::{FulltextHit, FulltextSearchOptions, SharedFulltextStore};
use serde_json::{Value, json};

const BUDGET: usize = 10_500;

/// 读取全文索引并投影所请求的命中窗口。
pub(super) fn fulltext(ws: &WorkspaceSnapshot, store: Option<&SharedFulltextStore>, args: &Value) -> Result<Value, AgentError> {
    let query = args["query"].as_str().map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    let Some(store) = store else { return Ok(json!({"hits":[],"count":0,"total":0,"offset":offset(args),"nextOffset":null,"truncated":false,"note":"全文索引未就绪"})); };
    let offset = offset(args);
    let limit = args["limit"].as_u64().unwrap_or(10).clamp(1,30) as usize;
    let attachment_id = args["attachmentId"].as_str().map(str::to_owned);
    let options = FulltextSearchOptions { attachment_id, defer_snippets: true, ..Default::default() };
    let page_offset = args["pageOffset"].as_u64().unwrap_or(0).min(usize::MAX as u64) as usize;
    let (total, truncated, hits) = indexed_hits(store, query, options, offset, limit, page_offset)?;
    let rows = bounded(hits.iter().enumerate().map(|(i,hit)| hit_json(ws, hit, offset+i, page_offset)))?;
    let pages_truncated = rows.iter().any(|row| row["pagesTruncated"]==true);
    let mut out = pagination("hits", rows, total, offset);
    out["indexTruncated"] = json!(truncated);
    out["totalIsLowerBound"] = json!(truncated);
    out["truncated"] = json!(truncated || pages_truncated || out["truncated"] == true);
    Ok(out)
}

/// 从索引中选取命中及页码窗口并填充片段。
fn indexed_hits(store: &SharedFulltextStore, query: &str, options: FulltextSearchOptions,
    offset: usize, limit: usize, page_offset: usize) -> Result<(usize,bool,Vec<FulltextHit>),AgentError> {
    store.with_store(|s| -> Result<_, litboard_search::SearchError> {
        let result = s.search(query, options)?;
        let total = result.hits.len();
        let mut hits: Vec<_> = result.hits.into_iter().skip(offset).take(limit).collect();
        for hit in &mut hits { hit.pages = hit.pages.iter().skip(page_offset).take(200).copied().collect(); }
        s.fill_snippets(query, Default::default(), &mut hits)?;
        Ok((total, result.truncated, hits))
    }).map_err(|e| AgentError::PersistenceFailed(e.to_string()))
}

/// 保留附件身份并转换命中页和片段页。
fn hit_json(ws: &WorkspaceSnapshot, hit: &FulltextHit, hit_offset: usize, page_offset: usize) -> Value {
    let title = ws.papers.iter().find(|p| p.id.as_str() == hit.paper_id && p.deleted_at.is_none())
        .map(|p| clip(&p.title, 400)).unwrap_or_default();
    let pages: Vec<_> = hit.pages.iter().map(|p| p+1).collect();
    let snippets: Vec<_> = hit.snippets.iter().map(|s| json!({"page":s.page+1,"text":s.text})).collect();
    let next = page_offset.saturating_add(pages.len());
    json!({"paperId":hit.paper_id,"attachmentId":hit.attachment_id,"title":title,
        "count":hit.count,"pages":pages,"snippets":snippets,"hitOffset":hit_offset,"pageOffset":page_offset,
        "pagesTruncated":next<hit.count,"nextPageOffset":(next<hit.count).then_some(next),
        "truncated":hit.truncated || next<hit.count})
}

/// 按文献、附件及关键词分页列出批注。
pub(super) fn annotations(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let pid = args["paperId"].as_str().unwrap_or("").trim();
    let attachment = args["attachmentId"].as_str().unwrap_or("").trim();
    let q = args["query"].as_str().unwrap_or("").trim().to_lowercase();
    let offset = offset(args);
    let limit = args["limit"].as_u64().unwrap_or(50).clamp(1,50) as usize;
    let matches = ws.papers.iter().filter(|p| p.deleted_at.is_none() && (pid.is_empty() || p.id.as_str()==pid))
        .flat_map(|p| p.pdf_annotations.iter().map(move |a| (p,a)))
        .filter(|(_,a)| (attachment.is_empty() || a.attachment_id==attachment)
            && (q.is_empty() || a.text.to_lowercase().contains(&q) || a.comment.to_lowercase().contains(&q)));
    let total = matches.clone().count();
    let rows = bounded(matches.skip(offset).take(limit).map(|(p,a)| annotation_json(p,a)))?;
    let mut out = pagination("annotations", rows, total, offset);
    if !pid.is_empty() { out["paperId"] = json!(pid); }
    Ok(out)
}

/// 输出单条批注的稳定身份及一基页码。
pub(crate) fn annotation_json(p: &PaperSnapshot, a: &AnnotationSnapshot) -> Value {
    json!({"paperId":p.id.as_str(),"paperTitle":clip(&p.title,400),"id":a.id.as_str(),
        "attachmentId":a.attachment_id,"page":a.position.page_index.filter(|i| *i>=0).and_then(|i| i.checked_add(1)),
        "kind":a.kind,"type":a.kind,"color":a.color,"text":clip(&a.text,400),"comment":clip(&a.comment,400),
        "textTruncated":a.text.chars().count()>400,"commentTruncated":a.comment.chars().count()>400})
}

/// 限制文本长度并保留字符边界。
fn clip(value: &str, cap: usize) -> String { value.chars().take(cap).collect() }

/// 读取续取偏移。
fn offset(args: &Value) -> usize { args["offset"].as_u64().unwrap_or(0).min(usize::MAX as u64) as usize }

/// 按完整记录限制模型响应大小，保留连续窗口。
fn bounded(rows: impl IntoIterator<Item=Value>) -> Result<Vec<Value>, AgentError> {
    let mut result = Vec::new();
    let mut used = 0;
    for row in rows {
        used += row.to_string().chars().count()+1;
        if used > BUDGET {
            if result.is_empty() { return Err(AgentError::BudgetExceeded("单条记录超过工具结果预算".into())); }
            break;
        }
        result.push(row);
    }
    Ok(result)
}

/// 生成统一分页元数据。
fn pagination(key: &str, rows: Vec<Value>, total: usize, offset: usize) -> Value {
    let count = rows.len();
    let end = offset.saturating_add(count);
    let mut result = json!({"count":count,"total":total,"offset":offset,"truncated":end<total,
        "nextOffset":(end<total).then_some(end)});
    result[key] = json!(rows);
    result
}
