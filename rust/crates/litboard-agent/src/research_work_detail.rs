//! 有界调研详情及摘要、来源片段与原生编号的序列化。

use crate::AgentError;
use litboard_research::{ResearchWork, SharedResearchDb, normalize_doi, openalex_work_id};
use serde_json::{Value, json};

const DETAIL_CAP: usize = 11_500;

/// 按旧调研 ID 或现有 DOI 参数回读存活题录。
pub(crate) fn get(db: &SharedResearchDb, args: &Value) -> Result<Value, AgentError> {
    let id = identifier(args, "workId")?;
    let doi = identifier(args, "doi")?.map(normalize_doi);
    if id.is_none() && doi.as_ref().is_none_or(String::is_empty) {
        return Err(AgentError::InvalidInput("缺少 workId 或有效 DOI".into()));
    }
    let row = db.with_db(|d| -> Result<_, litboard_research::ResearchError> {
        let selected = if let Some(id) = id {
            let normalized = openalex_work_id(id);
            if normalized.is_empty() { Some(id.to_owned()) }
            else { d.find_by_ext_id("openalex", &normalized)?.or(Some(normalized)) }
        } else { d.find_by_ext_id("doi", doi.as_deref().unwrap_or_default())? };
        match selected {
            Some(id) => Ok(d.get_works(&[id])?.pop()),
            None => Ok(None),
        }
    }).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let row = row.ok_or_else(|| AgentError::NotFound("调研库未找到该文献".into()))?;
    if row.id.len() > 512 || row.id.chars().any(char::is_control) {
        return Err(AgentError::PersistenceFailed("调研题录编号无效".into()));
    }
    Ok(details(&row))
}

/// 阻止过长或控制字符标识进入回执。
fn identifier<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, AgentError> {
    let Some(value) = args.get(key).filter(|v| !v.is_null()) else { return Ok(None); };
    let id = value.as_str().map(str::trim).filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
        .ok_or_else(|| AgentError::InvalidInput(format!("无效文献标识 {key}")))?;
    Ok((!id.is_empty()).then_some(id))
}

/// 保留旧字段并给长题录留下清晰的省略信息。
pub(super) fn details(work: &ResearchWork) -> Value {
    let mut out = json!({"id":work.id,"workId":work.id,"title":clip(&work.title,600),"year":work.year,
        "source":clip(&work.source_name,200),"type":clip(&work.work_type,80),"citedBy":work.cited_by,
        "doi":"","pageUrl":"","oaUrl":"","authors":[],"keywords":[],"refs":[],"isOa":work.is_oa,
        "hasAbstract":!work.abstract_text.trim().is_empty(),"fulltextChars":work.fulltext_chars,"abstract":""});
    if !work.abstract_text.is_empty() {
        if let Some(provider) = &work.evidence_providers.abstract_provider {
            out["abstractProvider"] = json!(clip(provider,80));
        }
        add_abstract(&mut out, &work.abstract_text);
    }
    if !work.snippet.is_empty() { put(&mut out, "snippet", snippet(work, 600)); }
    for (key, raw) in [("doi", &work.doi), ("pageUrl", &work.page_url), ("oaUrl", &work.oa_url)] {
        if !raw.is_empty() { put_link(&mut out,key,raw); }
    }
    for (kind, field) in [("cnki","cnkiId"),("wanfang","wanfangId"),("cqvip","cqvipId"),
        ("pubscholar","pubscholarId"),("pmid","pmid"),("pmcid","pmcid"),("s2","s2Id"),("arxiv","arxivId")] {
        if let Some(id) = work.extra_ids.iter().find(|id| id.kind == kind) { put_link(&mut out,field,&id.value); }
    }
    add_list(&mut out,"authors",work.authors.iter().map(|a| a.name.as_str()),10);
    add_list(&mut out,"keywords",work.keywords.iter().map(String::as_str),10);
    add_list(&mut out,"refs",work.refs.iter().map(String::as_str),30);
    out
}

/// 片段保留原文前缀及真实提供方。
pub(super) fn snippet(work: &ResearchWork, limit: usize) -> Value {
    let text = clip(&work.snippet, limit);
    let omitted = work.snippet.chars().count() - text.chars().count();
    json!({"source":"snippet","provider":work.evidence_providers.snippet_provider.as_deref().map(|s| clip(s,80)),
        "text":text,"textOmittedChars":omitted})
}

/// 按 Unicode 字符裁剪正文或展示字段。
pub(super) fn clip(text: &str, limit: usize) -> String { text.chars().take(limit).collect() }

/// 保留摘要原文，并按转义后的长度校验回执。
fn add_abstract(out: &mut Value, raw: &str) {
    let total = raw.chars().count();
    for limit in [2000, 1600, 1200, 800, 400, 100, 0] {
        let excerpt = clip(raw, limit);
        let omitted = total - excerpt.chars().count();
        out["abstractOmittedChars"] = json!(omitted);
        if put(out, "abstract", json!(excerpt)) { break; }
    }
}

/// 完整值超出预算时还原原字段。
fn put(out: &mut Value, key: &str, value: Value) -> bool {
    let object = out.as_object_mut().expect("detail object");
    let old = object.insert(key.to_owned(), value);
    if out.to_string().chars().count() <= DETAIL_CAP - 320 { return true; }
    let object = out.as_object_mut().expect("detail object");
    if let Some(old) = old { object.insert(key.to_owned(), old); } else { object.remove(key); }
    false
}

/// 链接和编号必须完整，省略时给出字段名。
fn put_link(out: &mut Value, key: &str, raw: &str) {
    if raw.len() <= 1200 && !raw.chars().any(char::is_control) && put(out,key,json!(raw)) { return; }
    if !out["omittedFields"].is_array() { out["omittedFields"] = json!([]); }
    out["omittedFields"].as_array_mut().expect("array").push(json!(key));
}

/// 保留有限条目，并报告列表实际省略数量。
fn add_list<'a>(out: &mut Value, key: &str, values: impl ExactSizeIterator<Item = &'a str>, limit: usize) {
    let total = values.len();
    let mut shown = 0;
    for raw in values.take(limit) {
        let mut list = out[key].clone();
        list.as_array_mut().expect("array").push(json!(clip(raw,100)));
        if !put(out,key,list) { break; }
        shown += 1;
    }
    if total > shown { out[format!("{key}Omitted")] = json!(total - shown); }
}
