//! 连接发现工作区、后台检索、调研库和文献库。
#![forbid(unsafe_code)]
use crate::state::{AppState, DispatchEffects};
use crate::settings_bg::BgJobResult;
use litboard_ui::{AddPaperDraft, research_view::{Action, t}};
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
        }
    }

    /// 校验查询后选择本地或异步网络检索。
    fn search_discovery(&mut self) {
        use DiscoverySource::*;
        let v = &mut self.view.integrations.discovery;
        let parse = |s: &str| if s.trim().is_empty() { Ok(None) } else { s.trim().parse::<i32>().map(Some) };
        let (Ok(year_from), Ok(year_to)) = (parse(&v.from), parse(&v.to)) else {
            v.status = t(self.view.language,"年份无效","Invalid year").into(); return;
        };
        if matches!((year_from, year_to), (Some(a), Some(b)) if a > b) || [year_from, year_to].into_iter().flatten().any(|y| !(1..=9999).contains(&y)) {
            v.status = t(self.view.language, "年份范围无效", "Invalid year range").into(); return;
        }
        let query = v.query.trim().to_owned();
        if v.source == "local" {
            self.local_discovery(WorkQuery { q: query, year_from, year_to, limit: 100, offset: 0 });
            return;
        }
        let sources = [OpenAlex,Crossref,SemanticScholar,PubScholar,Cnki,Wanfang,Cqvip]
            .into_iter().filter(|s| s.as_str() == v.source).collect();
        let query = DiscoveryQuery { query, sources, per_source: 15, year_from, year_to };
        let abstracts = v.abstracts;
        v.busy = true;
        v.status = t(self.view.language,"正在检索…","Searching…").into();
        self.settings_rt.bg.spawn(move |cancel| {
            let client = LiveDiscoveryClient::new(Arc::new(litboard_net::LiveHttpClient::new(Default::default())));
            let result = client.search(&query, &cancel).map_err(|e| e.to_string());
            BgJobResult::Discovery(result, year_from, year_to, abstracts)
        });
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
    pub(crate) fn finish_discovery(&mut self, result: Result<DiscoveryReport,String>, from: Option<i32>, to: Option<i32>, abstracts: bool) {
        let v = &mut self.view.integrations.discovery;
        v.busy = false;
        v.rows.clear();
        match result {
            Err(e) => v.status = e,
            Ok(report) => {
                for c in report.candidates {
                    if let Some(from) = from && c.work.year.is_none_or(|y| y < from) { continue; }
                    if let Some(to) = to && c.work.year.is_none_or(|y| y > to) { continue; }
                    if abstracts && c.work.abstract_text.trim().is_empty() { continue; }
                    let sources = c.found_in.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" · ");
                    v.rows.push((c.work, sources));
                }
                let errors = report.statuses.into_iter().filter_map(|s| {
                    let reason = s.error?;
                    if self.view.language == litboard_ui::UiLanguage::EnUs && let Some(url) = s.browser_url {
                        return Some(format!("{} unavailable. Sign in or verify in your browser at {url}", s.source.as_str()));
                    }
                    Some(reason)
                }).collect::<Vec<_>>().join(" · ");
                v.status = format!("{} {}  {errors}", v.rows.len(), t(self.view.language,"条结果","results"));
            }
        }
    }

    /// 按 DOI 或标题去重后复用入库流程。
    fn save_discovery(&mut self, w: ResearchWork, fx: &mut DispatchEffects) {
        let duplicate = self.workspace_ref().papers.iter().any(|p| p.deleted_at.is_none() &&
            ((!w.doi.is_empty() && w.doi.eq_ignore_ascii_case(&p.doi)) ||
            w.title.trim().eq_ignore_ascii_case(p.title.trim())));
        if duplicate { fx.toast = Some(t(self.view.language,"已在文献库","Already saved").into()); return; }
        let authors = w.authors.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join("; ");
        let draft = AddPaperDraft { title: w.title, doi: w.doi, authors, venue: w.source_name,
            year: w.year.map(|y| y.to_string()).unwrap_or_default(), ..Default::default() };
        let draft_before = self.view.add_draft.clone();
        let old = std::mem::replace(&mut self.view.integrations.enrich.add_abstract, w.abstract_text);
        self.submit_add_paper_with_abstract(draft, fx);
        self.view.add_draft = draft_before;
        self.view.integrations.enrich.add_abstract = old;
    }

    /// 以所选文献为种子构图。
    fn discovery_graph(&mut self, index: usize, fx: &mut DispatchEffects) {
        let Some(db) = &self.research_db else { fx.toast = Some(t(self.view.language, "调研库不可用", "Research database unavailable").into()); return; };
        let rows = &self.view.integrations.discovery.rows;
        let Some((work,_)) = rows.get(index) else { return; };
        let works = rows.iter().map(|(w,_)| w.clone()).collect::<Vec<_>>();
        if let Err(e) = db.with_db_mut(|d| d.upsert_works(&works)) { fx.toast = Some(e.to_string()); return; }
        let refs = db.with_db(|d| d.get_works(&work.refs)).unwrap_or_default();
        let by_id = works.into_iter().chain(refs).map(|w| (w.id.clone(), w)).collect();
        let graph = build_citation_graph(std::slice::from_ref(&work.id), &by_id, GraphBuildOptions { depth: 2, max_nodes: 80 });
        self.view.graph_view = crate::research_bridge::project_citation_graph(&graph, db, &work.title);
        self.view.graph_view.open = true;
    }
}
