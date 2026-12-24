//! 显式批准的真实参考文献补库，不影响离线图分析。

use super::{ResearchToolDeps, args, research_error};
use crate::{AgentError, ToolExecutionContext, ToolRegistry, permissions::ToolSecurityPolicy};
use litboard_research::{LiveDiscoveryClient, ResearchDb, ResearchWork, SharedResearchDb, normalize_doi, openalex_work_id};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_REQUESTS: usize = 20;

/// 注册单独审批的网络补库入口。
pub(super) fn register(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let (db, discovery) = (deps.research_db.clone(), deps.discovery.clone());
    reg.register_approved_context_tool("graph_expand_references", "联网补查明确种子的真实参考文献", ToolSecurityPolicy {
        is_write:false, is_network:true, is_sensitive:true,
    }, move |raw,ctx| expand(&db,&discovery,raw,ctx));
}

/// 只请求可靠 DOI 或 OpenAlex 作品号，批量缓存结果。
fn expand(db: &SharedResearchDb, discovery: &LiveDiscoveryClient, raw: &Value, ctx: &ToolExecutionContext<'_>) -> Result<Value,AgentError> {
    args::check_args(raw,&args::ID_FIELDS)?;
    let ids = args::ids(raw,true)?.expect("required IDs");
    let candidates = db.with_db(|d| candidates(d,&ids,ctx)).map_err(|e| research_error(e,ctx.cancel))?;
    let mut rows = Vec::new();
    let mut failed = Vec::new();
    for id in candidates.iter().take(MAX_REQUESTS) {
        ctx.cancel.check()?;
        match discovery.resolve_work(id,ctx.cancel) {
            Ok(Some(work)) if matches_identity(&work,id) => rows.push(work),
            _ => failed.push(id.clone()),
        }
    }
    ctx.cancel.check()?;
    db.with_db_mut(|d| d.upsert_works(&rows)).map_err(|e| research_error(e,ctx.cancel))?;
    Ok(json!({"attempted":candidates.len().min(MAX_REQUESTS),"stored":rows.len(),"failed":failed,
        "remaining":candidates.len().saturating_sub(MAX_REQUESTS),"note":"已缓存真实来源题录。若此次回填种子后才获得参考文献，可再次补库；重新调用 build_graph 查看可验证的引用边。"}))
}

/// 查找缺失的可靠引用标识及尚无引用的种子。
fn candidates(db: &ResearchDb, ids: &[String], ctx: &ToolExecutionContext<'_>) -> Result<BTreeSet<String>,litboard_research::ResearchError> {
    let selected = db.graph_selection(ids,0,500,ctx.cancel)?;
    let mut requested: BTreeSet<_> = selected.missing.iter().filter_map(|id| remote_id(id)).collect();
    for work in db.get_works(&selected.seeds)? {
        if work.refs.is_empty() {
            if let Some(id) = remote_id(&work.id).or_else(|| remote_id(&work.doi)) { requested.insert(id); }
        } else {
            let refs: Vec<_> = work.refs.iter().filter_map(|id| remote_id(id)).collect();
            for chunk in refs.chunks(500) {
                let missing = db.graph_selection(chunk,0,500,ctx.cancel)?.missing;
                requested.extend(missing);
            }
        }
    }
    Ok(requested)
}

/// 拒绝题名、路径等非可靠查询输入。
fn remote_id(raw: &str) -> Option<String> {
    let oa = openalex_work_id(raw);
    if !oa.is_empty() { return Some(oa); }
    let doi = normalize_doi(raw);
    (!doi.is_empty()).then_some(doi)
}

/// 校验远端返回确实对应所请求的身份。
fn matches_identity(work: &ResearchWork, id: &str) -> bool {
    (!work.title.trim().is_empty()) && (openalex_work_id(&work.id)==id || normalize_doi(&work.doi)==id)
}
