//! 逐论点生成可追溯的原文候选。先按置信度排序，再轮流填充各组输出，保持 JSON 完整。

use super::{Row, text, LibraryKeys, search_coverage};
use serde_json::{Value, json};

const CAP: usize = 11_800;

pub(super) struct Finding {
    pub claim: String,
    pub routes: Vec<Value>,
    pub candidates: Vec<Value>,
    pub total: usize,
}

/// 截断长元数据，证据原文单独处理。
fn clip(raw: &str, cap: usize) -> String { raw.chars().take(cap).collect() }

/// 以真正入库的题录身份生成逐篇证据。
fn candidate(ws: &LibraryKeys, entry: &Row, evidence: Value) -> Value {
    let w = &entry.work;
    json!({
        "workId":w.id, "title":clip(&w.title,250), "doi":search_coverage::link(&w.doi), "year":w.year,
        "venue":clip(&w.source_name,100),"journalRank":clip(&w.rank_badge,100), "type":clip(&w.work_type,80),"citedBy":w.cited_by,
        "inResearch":true, "inLibrary":ws.contains(w), "foundIn":entry.sources,
        "pageUrl":search_coverage::link(&w.page_url), "oaPdf":search_coverage::link(&w.oa_url), "evidence":evidence,
    })
}

impl Finding {
    /// 优先展示摘要强匹配，疑似方向相反的原句保留提示。
    pub fn build(ws: &LibraryKeys, claims: &[String], rows: Vec<Row>, routes: Vec<Value>, limit: usize) -> Self {
        let mut ranked: Vec<_> = rows.iter().map(|row| (row, text::evaluate(claims, &row.work))).collect();
        ranked.sort_by_key(|(row, e)| std::cmp::Reverse((e.rank, row.sources.len(), row.work.cited_by)));
        let candidates = ranked.into_iter().take(limit).map(|(row, e)| candidate(ws, row, e.data)).collect();
        Self { claim: claims[0].clone(), routes, candidates, total: rows.len() }
    }

    /// 返回已获取但未全部展示的候选总数。
    fn header(&self) -> Value {
        let status = match self.candidates.first().and_then(|c| c["evidence"]["verdict"].as_str()) {
            Some("supports") => "supported",
            Some("partial") => "partial",
            _ if self.routes.iter().any(|r| r["ok"] == false || matches!(r["status"].as_str(), Some("failed" | "scan_limit"))) => "incomplete",
            _ => "not_found",
        };
        json!({"claim":clip(&self.claim,180), "claimOmittedChars":self.claim.chars().count().saturating_sub(180),
            "status":status,"routes":self.routes,"candidateTotal":self.total,"omittedCandidates":self.total,"candidates":[]})
    }
}

/// 收紧拥挤的输出，仍保留原句的未修改前缀与来源。
fn minimal(candidate: &Value, cap: usize) -> Value {
    let mut evidence = candidate["evidence"].clone();
    let text = evidence["text"].as_str().unwrap_or_default();
    if text.chars().count() > cap {
        let omitted = text.chars().count() - cap;
        evidence["text"] = json!(clip(text,cap));
        evidence["textOmittedChars"] = json!(evidence["textOmittedChars"].as_u64().unwrap_or(0) + omitted as u64);
        if evidence["verdict"] == "supports" { evidence["note"] = json!("节选不完整，请回读摘要核验原句"); }
    }
    json!({"workId":candidate["workId"],"foundIn":candidate["foundIn"],"evidence":evidence})
}

/// 按剩余空间尝试放入一条完整记录。
fn try_insert(out: &mut Value, group: usize, row: Value, budget: usize) -> bool {
    out["claims"][group]["candidates"].as_array_mut().expect("array").push(row);
    if out.to_string().chars().count() > budget {
        out["claims"][group]["candidates"].as_array_mut().expect("array").pop();
        return false;
    }
    let left = out["claims"][group]["omittedCandidates"].as_u64().unwrap_or_default();
    out["claims"][group]["omittedCandidates"] = json!(left.saturating_sub(1));
    out["omittedCandidates"] = json!(out["omittedCandidates"].as_u64().unwrap_or(0).saturating_sub(1));
    true
}

/// 多个论点时优先保住各自第一条证据。
fn distribute(out: &mut Value, rows: &[Finding]) {
    let mut remaining = rows.iter().filter(|r| !r.candidates.is_empty()).count();
    for round in 0..10 {
        for (index, group) in rows.iter().enumerate() {
            let Some(item) = group.candidates.get(round) else { continue };
            if round == 0 { remaining -= 1; }
            let budget = CAP.saturating_sub(remaining * 540);
            if try_insert(out,index,item.clone(),budget) { continue; }
            if round == 0 {
                for cap in [600,220,80] {
                    if try_insert(out,index,minimal(item,cap),budget) { break; }
                }
            }
        }
    }
}

/// 失败摘要和来源信息过长时优先缩短诊断。
pub(super) fn output(rows: Vec<Finding>, covered: usize, omitted: usize, failures: Vec<Value>) -> Value {
    let total: usize = rows.iter().map(|r| r.total).sum();
    let failures: Vec<_> = failures.into_iter().map(|mut row| {
        row["error"] = json!(clip(row["error"].as_str().unwrap_or_default(),128));
        row
    }).collect();
    let mut out = json!({"ok": total > 0 || failures.is_empty(), "claimCount":rows.len(),"omittedClaims":omitted,
        "remoteClaimsCovered":covered,"remoteClaimsSkipped":rows.len()-covered,
        "candidateTotal":total,"omittedCandidates":total,"omittedRouteFailures":failures.len().saturating_sub(6),
        "routeFailures":failures.iter().take(6).collect::<Vec<_>>(),"providerStats":provider_stats(&rows),
        "notes":["覆盖仅限已查询来源和扫描页，空值表示来源未给出统计。"],
        "claimKey":"supports 仅表示摘要原句与论点词面、方向相符，须核验语境。partial 为弱匹配。not_found 仅限此次检索范围。",
        "claims":rows.iter().map(Finding::header).collect::<Vec<_>>()});
    let compact = out.to_string().chars().count() > 6500;
    if compact { compact_routes(&mut out); }
    distribute(&mut out,&rows);
    finish_routes(&mut out, &rows, compact);
    out
}

/// 汇总各渠道的实际调用次数、失败和取回数量。
fn provider_stats(rows: &[Finding]) -> Value {
    let mut stats = std::collections::BTreeMap::<&str,(usize,usize,u64)>::new();
    for route in rows.iter().flat_map(|row| &row.routes) {
        if route["ok"].as_bool().is_none() && !matches!(route["status"].as_str(), Some("ok" | "failed")) { continue; }
        let Some(source) = route["source"].as_str() else { continue; };
        let entry = stats.entry(source).or_default();
        entry.0 += 1;
        entry.1 += usize::from(route["ok"] == false || route["status"] == "failed");
        entry.2 += route["returned"].as_u64().or_else(||route["count"].as_u64()).unwrap_or(0);
    }
    json!(stats.into_iter().map(|(source,(queries,failed,returned))| {
        (source.to_owned(),json!({"queries":queries,"failed":failed,"returned":returned}))
    }).collect::<serde_json::Map<_,_>>())
}

/// 量大时用可解读的列名和行保留全部覆盖统计。
fn compact_routes(out: &mut Value) {
    out["routeColumns"] = json!(["source","status","returned","stored","pagesScanned","recordsScanned",
        "upstreamTotal","exhausted","shown","omitted","truncated"]);
    for row in out["claims"].as_array_mut().expect("array") {
        let routes = row.as_object_mut().expect("object").remove("routes").unwrap_or_default();
        row["routeTable"] = route_table(routes.as_array().expect("routes array"));
        row["routeDiagnosticsOmitted"] = json!(routes.as_array().expect("array").iter().filter(|r| r.get("error").is_some()).count());
        let claim = row["claim"].as_str().unwrap_or_default();
        let short = clip(claim,70);
        let additional = claim.chars().count().saturating_sub(70) as u64;
        row["claimOmittedChars"] = json!(row["claimOmittedChars"].as_u64().unwrap_or(0) + additional);
        row["claim"] = json!(short);
    }
}

/// 紧凑排列逐源统计，不丢掉失败与未知值。
fn route_table(routes: &[Value]) -> Value {
    json!(routes.iter().map(|r| {
        let c = &r["coverage"];
        json!([r["source"],r["status"],r.get("returned").unwrap_or(&r["count"]),r["stored"],c["pagesScanned"],
            c["recordsScanned"],c["upstreamTotal"],c["exhausted"],r["shown"],r["omitted"],r["truncated"]])
    }).collect::<Vec<_>>())
}

/// 按进入回执的证据更新各渠道展示和截断统计。
fn finish_routes(out: &mut Value, rows: &[Finding], compact: bool) {
    for (group, source) in out["claims"].as_array_mut().expect("array").iter_mut().zip(rows) {
        let mut routes = source.routes.clone();
        search_coverage::mark_shown(&mut routes, group["candidates"].as_array().expect("array"));
        if compact { group["routeTable"] = route_table(&routes); } else { group["routes"] = json!(routes); }
    }
}
