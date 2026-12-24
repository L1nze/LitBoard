//! 设置页批量缺摘要扫描、失败轮转及回填计数。

use super::{BackfillReport, ServiceEndpoints};
use litboard_net::{CancelToken, HttpClient, LiveHttpClient, SafeHttpConfig, UrlPolicy, parse_url};
use litboard_research::{LiveDiscoveryClient, ResearchDb, abstract_store::AbstractTarget};
use std::{path::Path, sync::Arc, time::{Duration, Instant}};

/// 生产入口；公开学术域允许 HTTPS，隔离测试允许本机回环。
pub(super) fn run(library_dir: &Path, email: &str, elsevier_key: &str, endpoints: &ServiceEndpoints, cancel: Option<CancelToken>) -> Result<BackfillReport,String> {
    let config = SafeHttpConfig {url_policy:UrlPolicy::HttpsOrLocalhost, max_bytes:2*1024*1024, default_timeout_ms:15_000, ..Default::default()};
    with_http(library_dir,email,elsevier_key,endpoints,Arc::new(LiveHttpClient::new(config)),cancel)
}

/// 与生产共用扫描和级联，仅传输由测试或宿主注入。
pub fn with_http(library_dir: &Path, email: &str, elsevier_key: &str, endpoints: &ServiceEndpoints, http: Arc<dyn HttpClient>, cancel: Option<CancelToken>) -> Result<BackfillReport,String> {
    let cancel = cancel.unwrap_or_default();
    let mut report = BackfillReport::default();
    if cancel.is_cancelled() { report.cancelled = true; return Ok(report); }
    validate_base(&endpoints.crossref_base,"https://api.crossref.org")?;
    validate_base(&endpoints.openalex_base,"https://api.openalex.org")?;
    let client = LiveDiscoveryClient::new(http).with_endpoints(endpoints.openalex_base.clone(),endpoints.crossref_base.clone(),String::new())
        .with_scopus("https://api.elsevier.com".into(),elsevier_key.trim().into());
    let mut db = ResearchDb::open(library_dir).map_err(|_|"调研库打开失败".to_string())?;
    let candidates = db.abstract_backfill_targets(100).map_err(|_|"缺摘要文献扫描失败".to_string())?;
    report.scanned = candidates.len();
    let deadline = Instant::now() + Duration::from_secs(240);
    for target in candidates {
        if cancel.is_cancelled() { report.cancelled = true; break; }
        if Instant::now()>=deadline { report.timed_out = true; break; }
        fill_one(&client,&mut db,&target,email,&cancel,deadline,&mut report);
        if report.rate_limited || report.cancelled || report.timed_out { break; }
    }
    Ok(report)
}

/// 请求单篇调研文献缺失摘要，保存并累计回填结果。
fn fill_one(client: &LiveDiscoveryClient, db: &mut ResearchDb, target: &AbstractTarget, email: &str, cancel: &CancelToken, deadline: Instant, report: &mut BackfillReport) {
    match db.mark_abstract_attempt(target,cancel) {
        Ok(true) => report.attempted += 1,
        Ok(false) => { report.skipped += 1; return; }
        Err(_) => { if cancel.is_cancelled() { report.cancelled = true; } else { report.failed += 1; } return; }
    }
    let fetched = client.fetch_missing_abstract(&target.doi,email,cancel,deadline);
    report.rate_limited |= fetched.rate_limited;
    report.cancelled |= fetched.cancelled;
    report.timed_out |= fetched.timed_out;
    if report.cancelled { return; }
    let Some(found) = fetched.found else { report.failed += 1; return; };
    if Instant::now()>=deadline { report.timed_out = true; return; }
    match db.store_abstract(target,&found.text,found.source,false,cancel) {
        Ok(saved) if saved.updated>0 => report.updated += saved.updated,
        Ok(_) => report.skipped += 1,
        Err(_) if cancel.is_cancelled() => report.cancelled = true,
        Err(_) => report.failed += 1,
    }
}

/// 校验摘要服务地址属于官方端点或本机测试回环。
fn validate_base(base: &str, official: &str) -> Result<(),String> {
    if base.trim_end_matches('/') == official { return Ok(()); }
    let parsed = parse_url(base).map_err(|_|"摘要检索服务地址无效".to_string())?;
    if matches!(parsed.host.as_str(),"localhost"|"127.0.0.1"|"::1") && matches!(parsed.scheme.as_str(),"http"|"https") { return Ok(()); }
    Err("摘要检索仅允许官方服务或隔离回环测试端点".into())
}
