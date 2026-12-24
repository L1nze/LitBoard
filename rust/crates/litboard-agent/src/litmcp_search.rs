//! 共享 LitMCP 的检索参数。指定的来源、语义授权与筛选条件不会被默认搜索替代。

use super::{parse_document_type, save_results, screening};
use crate::{AgentError, ResearchToolDeps, ToolDefinition, ToolRegistry};
use litboard_net::CancelToken;
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{DiscoveryQuery, DiscoverySource, LiveDiscoveryClient, SharedResearchDb};
use serde_json::{Value,json};

const ROUTES: &[(&str, &str)] = &[
    ("search_keyword", "OpenAlex 关键词检索。可仅指定筛选条件，检索结果按期刊条件筛选后写入调研库。"),
    ("search_semantic", "本轮用户明确开启语义检索后，向 OpenAlex 发送检索文本，最多 1500 字符。"),
    ("search_ids", "精确检索逗号分隔的 OpenAlex ID 或 DOI。"),
    ("search_chinese", "在 OpenAlex 定向检索中国期刊。"),
    ("search_multi", "并行检索新发表论文和预印本，days 为近几天，0 表示不限制。"),
    ("search_pubscholar", "检索 PubScholar 共享文献。"),
    ("search_wanfang", "按用户授权集合检索万方，未授权时提供浏览器入口。"),
    ("search_cnki", "检索知网，若需验证则返回人工继续链接。"),
    ("autocomplete", "用 OpenAlex 补全作者、机构、期刊、出版社或基金资助方的正式标识。"),
];

/// 工具实际执行与模型描述使用同一份路由。
pub(crate) fn register(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    for &(name, label) in ROUTES {
        let (client, db) = (deps.discovery.clone(), deps.research_db.clone());
        let (cancel, ws) = (deps.cancel.clone(), deps.workspace.clone());
        let can_fetch = fetchable(name) && client.pdf_fetch_enabled();
        reg.register_retrieval(name, label, true, can_fetch, move |args,_| {
            run(name, args, &client, &db, &ws, &cancel)
        });
    }
}

/// 提前验证，避免无效条件发出请求。
fn run(name: &str, args: &Value, client: &LiveDiscoveryClient, db: &SharedResearchDb,
       ws: &WorkspaceSnapshot, cancel: &CancelToken) -> Result<Value,AgentError> {
    cancel.check()?;
    if name == "autocomplete" {
        if args["entity_type"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(AgentError::InvalidInput("请选择 entity_type".into()));
        }
        return crate::extra_tools::exec_autocomplete_entity(client,args,cancel);
    }
    let screen = screening(args)?;
    client.validate_rank(&screen.journal_rank).map_err(|e|AgentError::InvalidInput(e.to_string()))?;
    let query = args["query"].as_str().unwrap_or_default().trim();
    let fetch = fulltext_limit(name, args)?;
    let result = match name {
        "search_wanfang" | "search_pubscholar" | "search_cnki" => {
            let q = native_query(name, query, args)?;
            client.clone().with_document_type(parse_document_type(args)?).screened_search(db, &q, &screen, false, cancel)
        }
        "search_multi" => client.search_multi(args, cancel).and_then(|r| client.screen_report(db,r,&screen,cancel)),
        _ => client.search_openalex_filtered(name, args, cancel).and_then(|r| client.screen_report(db,r,&screen,cancel)),
    };
    cancel.check()?;
    let selected = result.map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    let mut output = save_results(query, selected, db, ws, name, cancel)?;
    if fetch > 0 { retrieve(&mut output, fetch, client, db, cancel)?; }
    Ok(output)
}

/// 国内原生渠道固定单源，默认不强加年份下限。
fn native_query(name: &str, query: &str, args: &Value) -> Result<DiscoveryQuery,AgentError> {
    if query.is_empty() || query.chars().count() > 1000 {
        return Err(AgentError::InvalidInput("请提供 1 至 1000 字符的检索词".into()));
    }
    let source = match name {
        "search_wanfang" => DiscoverySource::Wanfang,
        "search_pubscholar" => DiscoverySource::PubScholar,
        "search_cnki" => DiscoverySource::Cnki,
        _ => return Err(AgentError::InvalidInput("未知中文检索渠道".into())),
    };
    let limit = match args.get("limit") {
        None => 20,
        Some(value) => value.as_u64().filter(|n| (1..=25).contains(n))
            .ok_or_else(|| AgentError::InvalidInput("检索上限应为 1 到 25".into()))?,
    };
    Ok(DiscoveryQuery { query:query.into(), sources:vec![source], per_source:limit as usize, year_from:None, year_to:None })
}

/// 仅对能筛查的入口注入统一期刊条件描述。
pub(crate) fn add_rank(def: &mut ToolDefinition) {
    if matches!(def.name.as_str(), "search_papers"|"search_semanticscholar"|"search_crossref"|"search_scopus"|"find_literature")
        || (def.name != "autocomplete" && ROUTES.iter().any(|(name,_)| def.name == *name)) {
        let field = json!({"type":"string","description":"可选期刊条件。如 中科院1区,JCR Q1、CCF A 或 SCI+IF>=5。仅保留符合条件的文献。"});
        def.parameters["properties"]["journal_rank"] = field.clone();
        if !ROUTES.iter().any(|(name,_)| def.name == *name) {
            def.parameters["properties"]["journalRank"] = field;
        }
    }
}

/// 窄化每项参数，避免模型在错误入口传递检索词。
pub(crate) fn definitions() -> Vec<ToolDefinition> {
    ROUTES.iter().map(|&(name, label)| {
        let mut props = json!({"query":{"type":"string"}});
        let mut required = vec!["query"];
        match name {
            "autocomplete" => {
                required.push("entity_type");
                props["entity_type"] = json!({"type":"string","enum":["authors","sources","institutions","funders","publishers","concepts"]});
            }
            "search_keyword" | "search_chinese" | "search_semantic" => {
                if name == "search_keyword" { required.clear(); }
                openalex_fields(&mut props, name);
            }
            "search_ids" => {}
            "search_multi" => {
                props["days"] = json!({"type":"integer","minimum":0});
                props["limit"] = json!({"type":"integer","minimum":1,"maximum":50});
                props["sources"] = json!({"type":"string","description":"逗号分隔 arxiv,crossref,pubmed,preprints,semantic_scholar 中的来源"});
            }
            _ => {
                props["limit"] = json!({"type":"integer","minimum":1,"maximum":25});
                props["documentType"] = json!({"type":"string","enum":["journal","master","doctoral"]});
            }
        }
        if fetchable(name) { add_fulltext_fields(&mut props); }
        let parameters = json!({"type":"object","properties":props,"required":required});
        ToolDefinition {name:name.into(),description:label.into(),parameters}
    }).collect()
}

/// OpenAlex 论文筛选器只接受声明的字段。
fn openalex_fields(props: &mut Value, name: &str) {
    props["publication_year"] = json!({"type":"string","description":"YYYY、YYYY-YYYY 或 >2021"});
    props["cited_by_count"] = json!({"type":"string"});
    props["page"] = json!({"type":"integer","minimum":1});
    if name == "search_chinese" { return; }
    for key in ["author_id","cited_by","cites","source_id","source_country_code","institution_id",
                "publisher_id","funder_id","related_to"] {
        props[key] = json!({"type":"string"});
    }
}

/// 只有三个明确约定的检索工具允许附带获取正文。
fn fetchable(name: &str) -> bool { matches!(name,"search_keyword"|"search_ids"|"search_semantic") }

/// 区分存储文字与另外下载 PDF 文件。
fn add_fulltext_fields(props: &mut Value) {
    props["fetch_fulltext"] = json!({"type":"boolean","default":false,"description":"仅需要方法或参数证据时才申请获取可访问正文。"});
    props["fulltext_limit"] = json!({"type":"integer","minimum":1,"maximum":5,"default":2});
    props["use_openalex_content_api"] = json!({"type":"boolean","enum":[false]});
}

/// 正文预算必须在检索之前验证。
fn fulltext_limit(name:&str, args:&Value) -> Result<usize, AgentError> {
    if args["fetch_fulltext"] != true { return Ok(0); }
    if !fetchable(name) { return Err(AgentError::InvalidInput("当前来源不支持直接获取正文".into())); }
    match args.get("fulltext_limit") {
        None => Ok(2),
        Some(n) => n.as_u64().filter(|n| (1..=5).contains(n)).map(|n|n as usize)
            .ok_or_else(|| AgentError::InvalidInput("单次正文获取上限应为 1 到 5".into())),
    }
}

/// 已保存题录始终保留，只对可见候选做有界补充。
fn retrieve(out: &mut Value, limit:usize, disc:&LiveDiscoveryClient, db:&SharedResearchDb, cancel:&CancelToken) -> Result<(),AgentError> {
    use crate::extra_tools::research_text_fetch::fetch_research_text;
    let mut fetched=0;
    for work in out["works"].as_array_mut().expect("works").iter_mut().take(limit) {
        cancel.check()?;
        let id = work["workId"].as_str().unwrap_or_default();
        let status = match fetch_research_text(disc,db,id,cancel) {
            Ok(true) => { fetched+=1; "saved" }
            Ok(false) => "unchanged",
            Err(AgentError::Cancelled) => return Err(AgentError::Cancelled),
            Err(AgentError::PersistenceFailed(_)) => "save_failed",
            Err(_) => "unavailable",
        };
        work["fulltextFetch"] = json!(status);
    }
    out["fulltextAdded"] = json!(fetched);
    Ok(())
}
