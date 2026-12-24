//! 通过已选官方来源人工继续检索，保持查询和筛选条件绑定。
use super::{AppState, BgJobResult, DispatchEffects, DiscoverySource, t};
use litboard_ui::research_view::DiscoveryView;

impl AppState {
    /// 仅在用户点击后打开当前检索的固定官网。
    pub(super) fn open_source(&mut self, source: DiscoverySource, fx: &mut DispatchEffects) {
        let v = &mut self.view.integrations.discovery;
        if v.busy { return; }
        let Some(url) = official_url(v, source) else { return; };
        if litboard_platform::open_external_url(&url).is_err() {
            fx.toast = Some(t(self.view.language,"无法打开官网","Could not open official site").into());
        }
        if litboard_research::chinese_page::supports(source) && v.page_source != Some(source) {
            v.page_text.clear();
            v.page_source = Some(source);
        }
    }

    /// 仅对用户选择的来源导入一页，沿用后台取消和入库流程。
    pub(super) fn continue_source(&mut self, source: DiscoverySource) {
        let v = &mut self.view.integrations.discovery;
        if v.busy || v.page_source != Some(source) || official_url(v,source).is_none() { return; }
        let Some(mut request) = v.request.clone() else { return; };
        let Some(db) = self.research_db.clone() else { return; };
        if v.page_text.trim().is_empty() {
            v.status = t(self.view.language,"请先粘贴公开结果区 HTML","Paste the public results HTML first").into();
            return;
        }
        let input = std::mem::take(&mut v.page_text);
        v.busy = true;
        v.importing_page = true;
        request.query.sources = vec![source];
        let client = self.discovery_client(false).with_document_type(Some(&request.kind));
        self.settings_rt.bg.spawn(move |cancel| {
            let result = client.import_chinese_page(&request.query,&input,&cancel)
                .and_then(|mut report| {
                    if request.screen.abstracts { report.candidates.retain(|c| !c.work.abstract_text.trim().is_empty()); }
                    client.screen_report(&db, report, &request.screen, &cancel)
                }).map(Box::new).map_err(|e| e.to_string());
            BgJobResult::Discovery(result,request.query.year_from,request.query.year_to,request.screen.abstracts)
        });
        self.settings_rt.bg.discovery_cancel = self.settings_rt.bg.active_cancel.clone();
    }
}

/// 重新生成唯一合法地址，拒绝缓存或响应中替换的链接。
fn official_url(v: &DiscoveryView, source: DiscoverySource) -> Option<String> {
    let request = v.request.as_ref()?;
    let route = v.routes.iter().find(|r| r.source == source)?;
    let url = litboard_research::chinese_page::official_query_url(source, &request.query, &request.kind)?;
    (route.browser_url.as_ref() == Some(&url)).then_some(url)
}

/// 更新单个来源，保留其他来源已显示的结果。
pub(super) fn replace_source(v: &mut DiscoveryView, source: DiscoverySource) {
    v.routes.retain(|route| route.source != source);
    v.rows.retain_mut(|(_, providers)| {
        *providers = providers.split(" · ").filter(|name| *name != source.as_str()).collect::<Vec<_>>().join(" · ");
        !providers.is_empty()
    });
}

/// 合并同一调研身份的显示来源。
pub(super) fn add_row(v: &mut DiscoveryView, work: litboard_research::ResearchWork, sources: String) {
    if let Some((existing, providers)) = v.rows.iter_mut().find(|(w,_)| w.id == work.id) {
        *existing = work;
        *providers = format!("{providers} · {sources}");
    } else {
        v.rows.push((work, sources));
    }
}
