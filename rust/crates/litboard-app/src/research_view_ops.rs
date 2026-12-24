//! 连接发现工作区、后台检索、调研库和文献库。
#![forbid(unsafe_code)]
#[path = "research_source_ops.rs"]
mod sources;
use crate::state::{AppState, DispatchEffects};
use litboard_platform::DialogRequest;
use crate::settings_bg::BgJobResult;
use litboard_research::discovery_live::{Screen, Screened};
use litboard_ui::research_view::{Action, t};
use litboard_research::{DiscoveryReport, DiscoveryQuery, DiscoverySource, LiveDiscoveryClient,
    ResearchWork, WorkQuery, GraphBuildOptions, build_citation_graph};
use std::sync::Arc;

impl AppState {
    /// 分发发现工作区操作。
    pub(crate) fn discovery(&mut self, action: Action, fx: &mut DispatchEffects) {
        let lang = self.view.language;
        let view = &mut self.view.integrations.discovery;
        match action {
            Action::Search if !view.busy => self.search_discovery(),
            Action::Search => (),
            Action::Cancel => {
                if !view.busy { return; }
                if let Some(token) = &self.settings_rt.bg.discovery_cancel { token.cancel(); }
                view.status = t(lang,"正在停止检索…","Stopping search…").into();
            }
            Action::Stats => {
                view.status = self.research_db.as_ref().and_then(|db| db.with_db(|d| d.stats()).ok())
                    .map(|s| format!("{} {} · {} {} · {} {}", s.total, t(lang,"篇文献","works"),
                        s.with_abstract, t(lang,"篇含摘要","abstracts"), s.sources, t(lang,"个来源","sources")))
                    .unwrap_or_else(|| t(lang,"调研库不可用","Research database unavailable").into());
            }
            Action::ImportToLibrary(i) => {
                if let Some((work, _)) = view.rows.get(i).cloned() { self.save_discovery(work, fx); }
            }
            Action::OpenCitationGraph(i) => self.discovery_graph(i, fx),
            Action::OpenSource(source) => self.open_source(source, fx),
            Action::ContinueSource(source) => self.continue_source(source),
            Action::ImportReferences if !view.busy && view.page_source.is_some() => {
                fx.file_dialog = Some(DialogRequest::OpenPapers);
            }
            Action::ImportReferences => (),
        }
    }

    /// 校验查询后选择本地或异步网络检索。
    fn search_discovery(&mut self) {
        let v = &mut self.view.integrations.discovery;
        let Some((year_from, year_to)) = parse_years(&v.from, &v.to) else {
            v.status = t(self.view.language, "年份范围无效", "Invalid year range").into();
            return;
        };
        let query = v.query.trim().to_owned();
        v.routes.clear();
        v.page_source = None;
        v.page_text.clear();
        v.request = None;
        if v.source == "local" {
            self.local_discovery(WorkQuery { q: query, year_from, year_to, limit: 100, offset: 0 });
            return;
        }
        let semantic = v.source == "openalex_semantic";
        let sources = if semantic { vec![DiscoverySource::OpenAlex] }
            else if v.source == "auto" || v.source.is_empty() { vec![] }
            else if let Some(source) = DiscoverySource::from_name(&v.source) { vec![source] }
            else { v.status = t(self.view.language, "无效文献来源", "Invalid paper source").into(); return; };
        self.start_network_discovery(DiscoveryQuery { query, sources, per_source: 15, year_from, year_to }, semantic);
    }

    /// 后台执行所选来源，取消使用现有设置任务令牌。
    fn start_network_discovery(&mut self, query: DiscoveryQuery, semantic: bool) {
        let Some(db) = self.research_db.clone() else {
            self.view.integrations.discovery.status = t(self.view.language, "调研库不可用", "Research database unavailable").into();
            return;
        };
        let client = self.discovery_client(semantic);
        let v = &mut self.view.integrations.discovery;
        let (year_from, year_to, abstracts) = (query.year_from, query.year_to, v.abstracts);
        let screen = Screen { journal_rank:v.journal_rank.trim().to_owned(), abstracts, open_access:false };
        if let Err(e) = client.validate_rank(&screen.journal_rank) {
            v.status = e.to_string();
            return;
        }
        let client = client.with_document_type(Some(&v.document_type));
        v.request = Some(litboard_ui::research_view::SourceRequest {
            query:query.clone(), kind:v.document_type.clone(), screen:screen.clone(),
        });
        v.busy = true;
        v.status = t(self.view.language,"正在检索…","Searching…").into();
        self.settings_rt.bg.spawn(move |cancel| {
            let result = client.screened_search(&db,&query,&screen,semantic,&cancel)
                .map(Box::new).map_err(|e| e.to_string());
            BgJobResult::Discovery(result, year_from, year_to, abstracts)
        });
        self.settings_rt.bg.discovery_cancel = self.settings_rt.bg.active_cancel.clone();
    }

    /// 只向实际选择的服务传递对应凭据。
    pub(crate) fn discovery_client(&self, semantic: bool) -> LiveDiscoveryClient {
        let creds = self.integrations.enrich.credentials();
        let elsevier = self.credentials.get(crate::cred_vault::CRED_ELSEVIER).ok().flatten().unwrap_or_default();
        LiveDiscoveryClient::new(Arc::new(litboard_net::LiveHttpClient::new(Default::default())))
            .with_service_keys(&creds.openalex_api_key, &creds.s2_api_key, &elsevier)
            .with_wanfang_key(self.credentials.get(crate::cred_vault::CRED_WANFANG).ok().flatten().unwrap_or_default())
            .with_rank_service(self.discovery_rank_config(), rank_transport())
            .with_semantic_access(semantic)
    }

    /// 主选渠道优先，仅使用已配置的密钥。
    fn discovery_rank_config(&self) -> litboard_research::quality::RankConfig {
        use crate::cred_vault::{CRED_RANK_EASYSCHOLAR,CRED_RANK_SCIGREAT};
        let first = self.settings.rank_provider.eq_ignore_ascii_case("easyscholar");
        litboard_research::quality::RankConfig {
            provider: if first { "easyscholar,scigreat" } else { "scigreat,easyscholar" }.into(),
            scigreat_key: self.credentials.get(CRED_RANK_SCIGREAT).ok().flatten().unwrap_or_default(),
            easyscholar_key: self.credentials.get(CRED_RANK_EASYSCHOLAR).ok().flatten().unwrap_or_default(),
        }
    }

    /// 检索本地调研库。
    fn local_discovery(&mut self, query: WorkQuery) {
        let v = &mut self.view.integrations.discovery;
        v.rows.clear();
        let Some(db) = &self.research_db else { v.status = t(self.view.language, "调研库不可用", "Research database unavailable").into(); return; };
        match db.with_db(|d| d.query_works(&query)) {
            Ok(result) => {
                v.rows = result.works.into_iter().filter(|w| !v.abstracts || !w.abstract_text.trim().is_empty())
                    .map(|w| (w,"Local".into())).collect();
                v.status = format!("{} {}", v.rows.len(), t(self.view.language,"条结果","results"));
            }
            Err(err) => v.status = err.to_string(),
        }
    }

    /// 应用结果并保留各渠道失败原因。
    pub(crate) fn finish_discovery(&mut self, result: Result<Box<Screened>,String>, from: Option<i32>, to: Option<i32>, abstracts: bool) {
        let cancelled = self.settings_rt.bg.discovery_cancel.take().is_some_and(|t| t.is_cancelled());
        let v = &mut self.view.integrations.discovery;
        v.busy = false;
        let importing = std::mem::take(&mut v.importing_page);
        if cancelled {
            v.status = t(self.view.language,"检索已停止","Search cancelled").into();
            return;
        }
        if !importing { v.rows.clear(); }
        let result = result.and_then(|selected| {
            let db = self.research_db.as_ref().ok_or(t(self.view.language, "调研库不可用", "Research database unavailable"))?;
            let saved = litboard_research::discovery_live::persist_discovery_report(db,selected.report)
                .map_err(|e| e.to_string())?;
            Ok((saved,selected.quality))
        });
        match result {
            Err(e) => v.status = e,
            Ok((report,quality)) => {
                if importing && let Some(source) = v.page_source.take() { sources::replace_source(v, source); }
                apply_discovery_results(v,report,self.view.language,from,to,abstracts);
                if let Some(stats) = quality { v.status.push_str(&rank_summary(stats,self.view.language)); }
            }
        }
    }

    /// 显式收藏复用调研身份核验和主库提交。
    fn save_discovery(&mut self, work: ResearchWork, fx: &mut DispatchEffects) {
        let lang = self.view.language;
        let folder = self.agent_target_folder(&serde_json::json!({}));
        let result = folder.and_then(|folder| {
            self.collect_one_work(&work.id, folder.as_deref(), &litboard_net::CancelToken::new())
        });
        fx.toast = Some(match result {
            Ok(receipt) if receipt["added"] == true => t(lang, "已添加新文献", "Paper saved").into(),
            Ok(_) => t(lang, "已在文献库，已核对来源信息", "Already saved; source metadata checked").into(),
            Err(error) => error,
        });
    }

    /// 以所选文献为种子构图。
    fn discovery_graph(&mut self, index: usize, fx: &mut DispatchEffects) {
        let Some(db) = &self.research_db else { fx.toast = Some(t(self.view.language, "调研库不可用", "Research database unavailable").into()); return; };
        let Some((work,_)) = self.view.integrations.discovery.rows.get(index) else { return; };
        let selection = db.with_db(|d| d.graph_selection(std::slice::from_ref(&work.id), 2, 80, &litboard_net::CancelToken::new()));
        let selected = match selection {
            Ok(selected) if !selected.seeds.is_empty() => selected,
            Ok(_) => { fx.toast = Some(t(self.view.language, "该文献尚未登记到调研库", "This paper is not in the research database").into()); return; }
            Err(e) => { fx.toast = Some(e.to_string()); return; }
        };
        let mut graph = build_citation_graph(&selected.seeds, &selected.works, GraphBuildOptions { depth: 2, max_nodes: 80 });
        graph.meta.hidden_nodes += selected.expansion_omitted;
        graph.meta.total_nodes += selected.expansion_omitted;
        self.view.graph_view = crate::research_bridge::project_citation_graph(&graph, db, &work.title);
        self.view.graph_view.open = true;
    }
}

/// 解析闭区间年份，空字段允许由来源自行决定。
fn parse_years(from: &str, to: &str) -> Option<(Option<i32>, Option<i32>)> {
    let parse = |s: &str| if s.trim().is_empty() { Some(None) }
        else { s.trim().parse::<i32>().ok().filter(|y| (1..=9999).contains(y)).map(Some) };
    let (from, to) = (parse(from)?, parse(to)?);
    if matches!((from, to), (Some(a), Some(b)) if a > b) { return None; }
    Some((from, to))
}

/// 展示最终身份及各来源错误。
fn apply_discovery_results(
    view: &mut litboard_ui::research_view::DiscoveryView, report: DiscoveryReport,
    lang: litboard_ui::UiLanguage, from: Option<i32>, to: Option<i32>, abstracts: bool,
) {
    for candidate in report.candidates {
        if from.is_some_and(|y| candidate.work.year.is_none_or(|year| year < y)) { continue; }
        if to.is_some_and(|y| candidate.work.year.is_none_or(|year| year > y)) { continue; }
        if abstracts && candidate.work.abstract_text.trim().is_empty() { continue; }
        let sources = candidate.found_in.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" · ");
        sources::add_row(view, candidate.work, sources);
    }
    let mut errors = Vec::new();
    for mut route in report.statuses {
        if litboard_research::chinese_page::supports(route.source) || route.source == DiscoverySource::PubScholar {
            if route.browser_url.is_none() && route.coverage.exhausted != Some(true) && let Some(req) = &view.request {
                route.browser_url = litboard_research::chinese_page::official_query_url(route.source, &req.query, &req.kind);
            }
            if route.error.is_some() && route.issue.is_none() && lang != litboard_ui::UiLanguage::EnUs {
                errors.extend(route.error.clone());
            }
            view.routes.push(route);
        } else { errors.extend(route.error); }
    }
    let errors = errors.join(" · ");
    view.status = format!("{} {}  {errors}", view.rows.len(), t(lang,"条结果","results"));
}

/// 分区凭据只发至选定的官方域名，不跟随跳转。
fn rank_transport() -> Arc<dyn litboard_net::HttpClient> {
    use litboard_net::{HostWhitelist, LiveHttpClient, SafeHttpConfig};
    let whitelist = HostWhitelist::from_domains(["open.scigreat.com","www.easyscholar.cc"]);
    Arc::new(LiveHttpClient::new(SafeHttpConfig {
        whitelist: Some(whitelist), max_redirects: 0, max_retries: 0,
        max_bytes: 2*1024*1024, default_timeout_ms: 10_000, ..Default::default()
    }))
}

/// 区分未知等级和已知但不符合筛选条件的文献。
fn rank_summary(r: litboard_research::quality::RankReport, lang: litboard_ui::UiLanguage) -> String {
    let channels = r.providers.join(" + ");
    let warnings = r.warnings.join(" · ");
    let label = if lang == litboard_ui::UiLanguage::EnUs {
        format!("Kept {}/{} · {} below target · {} unknown", r.kept,r.total,r.unmatched,r.unknown)
    } else {
        format!("保留 {}/{} 篇 · 未达标 {} 篇 · 未查到等级 {} 篇", r.kept,r.total,r.unmatched,r.unknown)
    };
    format!("  {}  {label}  {channels}  {warnings}",r.expression)
}
