//! 按论点查调研库和指定学术来源。只做词面核验，不触发语义搜索或全文下载。

#[path = "claim_filters.rs"]
mod filters;
#[path = "evidence_text.rs"]
mod text;
#[path = "evidence_result.rs"]
mod result;

use super::{parse_sources_arg, parse_year, resolve_work::LibraryKeys, search_coverage};
use crate::AgentError;
use litboard_net::CancelToken;
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{DiscoveryQuery, DiscoverySource, LiveDiscoveryClient, ResearchWork, SharedResearchDb, WorkQuery,
    discovery_live::persist_discovery_report};
use result::Finding;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

struct Row {
    work: ResearchWork,
    sources: Vec<&'static str>,
}

struct Request {
    claims: Vec<Vec<String>>,
    omitted: usize,
    route: DiscoveryQuery,
    per_claim: usize,
    budget: usize,
    end: Instant,
}

struct Search<'a> {
    db: &'a SharedResearchDb,
    library: LibraryKeys,
    screen: litboard_research::discovery_live::Screen,
    cancel: &'a CancelToken,
    client: LiveDiscoveryClient,
    failures: Vec<Value>,
    covered: usize,
}

/// 接受旧助手和 LitMCP 的两种参数拼写。
fn number(args: &Value, a: &str, b: &str, default: u64, max: u64) -> Result<usize,AgentError> {
    let Some(value) = args.get(a).or_else(|| args.get(b)).filter(|v| !v.is_null()) else {return Ok(default as usize)};
    let n = value.as_u64().ok_or_else(|| AgentError::InvalidInput(format!("{a} 必须为非负整数")))?;
    Ok(n.min(max) as usize)
}

/// 保留中英文论点的对应序号。
fn strings(value: Option<&Value>) -> Result<Vec<String>, AgentError> {
    let Some(value) = value.filter(|v| !v.is_null()) else {return Ok(Vec::new())};
    let list = value.as_array().ok_or_else(|| AgentError::InvalidInput("论点需为文本列表".into()))?;
    list.iter().map(|v| {
        let s = v.as_str().ok_or_else(|| AgentError::InvalidInput("论点必须是文本".into()))?;
        Ok(s.trim().to_owned())
    }).collect()
}

/// 每轮至多八个论点，显式传入的翻译必须逐项对齐。
fn claim_pairs(args: &Value) -> Result<(Vec<Vec<String>>,usize),AgentError> {
    let mut claims = strings(args.get("claims"))?;
    if claims.is_empty() {
        let raw = args["text"].as_str().unwrap_or_default();
        claims = text::sentences(raw).into_iter().map(str::to_owned).collect();
    }
    let translations = args.get("claimsEn").or_else(|| args.get("claims_en")).filter(|v| !v.is_null());
    let english = strings(translations)?;
    if translations.is_some() && english.len() != claims.len() {
        return Err(AgentError::InvalidInput("英文论点必须与原文一一对应".into()));
    }
    let omitted = claims.len().saturating_sub(8);
    let mut pairs = Vec::new();
    for (i, claim) in claims.into_iter().take(8).enumerate() {
        if claim.is_empty() {continue}
        let mut variants = vec![claim];
        if let Some(en) = english.get(i).filter(|s| !s.is_empty() && *s != &variants[0]) { variants.push(en.clone()); }
        if variants.iter().any(|s| s.chars().count()>1000) {
            return Err(AgentError::InvalidInput("单个论点超过 1000 字符，请拆分".into()));
        }
        pairs.push(variants);
    }
    if pairs.is_empty() { return Err(AgentError::InvalidInput("请提供 text 或 claims".into())); }
    Ok((pairs,omitted))
}

/// 对齐检索限额和年份范围。
fn parse(args: &Value) -> Result<Request, AgentError> {
    let (claims, omitted) = claim_pairs(args)?;
    let (from,to) = filters::years(args)?;
    if matches!((from,to), (Some(a),Some(b)) if a>b) { return Err(AgentError::InvalidInput("年份范围无效".into())); }
    let route = DiscoveryQuery {
        query:String::new(), sources:parse_sources_arg(args.get("sources"), &[])?,
        per_source:number(args,"routeLimit","route_limit",5,20)?.max(1),
        year_from:from, year_to:to,
    };
    let seconds = number(args,"timeoutSeconds","timeout_seconds",30,60)?.max(1);
    Ok(Request {
        claims, omitted, route, per_claim:number(args,"perClaim","per_claim",5,10)?.max(1),
        budget:number(args,"remoteClaimBudget","remote_claim_budget",4,4)?,
        end:Instant::now()+Duration::from_secs(seconds as u64),
    })
}

/// 优先长实词，中文选不同位置的匹配词。
fn anchors(claim: &str) -> Vec<String> {
    let mut words: Vec<_> = text::terms(claim).into_iter().collect();
    words.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
    words.into_iter().filter(|s| s.chars().count()>1).take(4).collect()
}

/// 同一存活身份合并来源，不按标题串接原句。
fn add(rows: &mut BTreeMap<String,Row>, work: ResearchWork, sources: &[&'static str]) {
    let row = rows.entry(work.id.clone()).or_insert_with(|| Row {work:work.clone(),sources:Vec::new()});
    row.work = work;
    for name in sources {
        if !row.sources.contains(name) {row.sources.push(name);}
    }
}

impl Search<'_> {
    /// 从全文或题名召回，证据只能来自原摘要或来源片段。
    fn recall_local(&self, pair: &[String], route: &DiscoveryQuery) -> Result<(BTreeMap<String,Row>,Value),AgentError> {
        let mut rows = BTreeMap::new();
        let (mut pages, mut scanned, mut exhausted) = (0,0,true);
        for word in pair.iter().flat_map(|s| anchors(s)) {
            self.cancel.check()?;
            let q = WorkQuery { q:word, year_from:route.year_from,year_to:route.year_to,limit:25,offset:0 };
            let batch = self.db.with_db(|db| db.query_works(&q))
                .map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
            pages += 1;
            scanned += batch.works.len();
            exhausted &= !batch.total_is_lower_bound;
            for work in batch.works { add(&mut rows,work,&["local"]); }
        }
        let coverage = json!({"source":"local","status":"ok","count":rows.len(),
            "coverage":{"pagesScanned":pages,"recordsScanned":scanned,"exhausted":exhausted}});
        Ok((rows,coverage))
    }

    /// 英文译文用于国际来源，中文来源继续使用原论点。
    fn remote_queries(pair: &[String], route: &DiscoveryQuery) -> Vec<DiscoveryQuery> {
        let mut query = route.clone();
        query.query = pair[0].clone();
        use DiscoverySource::*;
        if pair.len() == 1 {
            if query.sources.is_empty() {
                query.sources = vec![OpenAlex,Crossref,Arxiv,Pubmed,Preprints,SemanticScholar];
                if litboard_research::contains_cjk(&query.query) { query.sources.extend([Cnki,Wanfang]); }
            }
            return vec![query];
        }
        let mut international = query.clone();
        international.query = pair[1].clone();
        if query.sources.is_empty() {
            query.sources = vec![Cnki,Wanfang];
            international.sources = vec![OpenAlex,Crossref,Arxiv,Pubmed,Preprints,SemanticScholar];
        }
        let domestic = |s: &DiscoverySource| matches!(s,Cnki|Wanfang|Cqvip|PubScholar);
        query.sources.retain(domestic);
        international.sources.retain(|s| !domestic(s));
        [query,international].into_iter().filter(|r| !r.sources.is_empty()).collect()
    }

    /// 逐路记录真实响应和失败，不把请求失败当作没有文献。
    fn recall_remote(&mut self, q: &DiscoveryQuery, claim: &str, rows: &mut BTreeMap<String,Row>,
        routes: &mut Vec<Value>) -> Result<(),AgentError> {
        let response = self.client.screened_search(self.db,q,&self.screen,false,self.cancel);
        self.cancel.check()?;
        let selected = response.map_err(|e| AgentError::UpstreamError(e.to_string()))?;
        let report = selected.report;
        if let Some(r) = selected.quality {
            routes.push(json!({"source":"journal_rank","scope":"remote","kept":r.kept,"unknown":r.unknown,"unmatched":r.unmatched}));
        }
        for status in report.statuses.iter().filter(|s| s.error.is_some()) {
            self.failures.push(json!({"route":status.source.as_str(),"claim":claim.chars().take(60).collect::<String>(),
                "error":status.error.as_deref().map(search_coverage::safe_error)}));
        }
        let saved = persist_discovery_report(self.db, report)
            .map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
        routes.extend(search_coverage::routes(&saved));
        for c in saved.candidates {
            let sources = c.found_in.iter().map(|s| s.as_str()).collect::<Vec<_>>();
            add(rows,c.work,&sources);
        }
        Ok(())
    }

    /// 每个论点最多占一个远端名额，超额时只查本地。
    fn find(&mut self, request: &Request, pair: &[String]) -> Result<Finding,AgentError> {
        let (mut rows, local) = self.recall_local(pair,&request.route)?;
        let mut routes = vec![local];
        let online = self.covered < request.budget && Instant::now() < request.end;
        self.filter_local(&mut rows,online,&mut routes)?;
        if online && Instant::now() < request.end {
            self.covered += 1;
            for q in Self::remote_queries(pair,&request.route) {
                self.recall_remote(&q,&pair[0],&mut rows,&mut routes)?;
            }
        } else {
            routes.push(json!({"source":"remote","status":"skipped"}));
        }
        self.cancel.check()?;
        Ok(Finding::build(&self.library,pair,rows.into_values().collect(),routes,request.per_claim))
    }
}

/// 从主机批准的调研入口启动逐论点证据查找。
pub(crate) fn find(disc: &LiveDiscoveryClient, db: &SharedResearchDb, ws: &WorkspaceSnapshot, args: &Value,
    cancel: &CancelToken) -> Result<Value, AgentError> {
    let request = parse(args)?;
    let screen = super::screening(args)?;
    let rule = &screen.journal_rank;
    let valid = if request.budget == 0 { disc.validate_cached_rank(rule) } else { disc.validate_rank(rule) };
    valid.map_err(|e| AgentError::InvalidInput(e.to_string()))?;
    let mut search = Search {
        db, library:LibraryKeys::new(ws), cancel, screen, client:disc.with_deadline(request.end), failures:vec![], covered:0,
    };
    let mut rows = Vec::new();
    for claim in &request.claims {
        cancel.check()?;
        rows.push(search.find(&request,claim)?);
    }
    Ok(result::output(rows,search.covered,request.omitted,search.failures))
}
