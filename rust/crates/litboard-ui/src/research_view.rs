//! 文献发现工作区与双语标签。
#![forbid(unsafe_code)]
use crate::{UiAction, UiLanguage, UiViewState};
use cpui::Ui;
use litboard_research::ResearchWork;

/// 按界面语种选择标签。
pub fn t(lang: UiLanguage, zh: &'static str, en: &'static str) -> &'static str {
    if lang == UiLanguage::EnUs { en } else { zh }
}

/// 文献发现操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// 执行查询。
    Search,
    /// 停止当前检索。
    Cancel,
    /// 收藏结果。
    ImportToLibrary(usize),
    /// 打开引文图。
    OpenCitationGraph(usize),
    /// 刷新统计。
    Stats,
    /// 打开选定来源的官方检索页。
    OpenSource(litboard_research::DiscoverySource),
    /// 导入用户明确提供的公开列表。
    ContinueSource(litboard_research::DiscoverySource),
    /// 打开已有题录文件导入入口。
    ImportReferences,
}

/// 绑定检索时的原始条件，防止编辑草稿后误用旧链接。
#[derive(Clone, Debug)]
pub struct SourceRequest {
    /// 原始检索词和年份范围。
    pub query: litboard_research::DiscoveryQuery,
    /// 原始文献类别。
    pub kind: String,
    /// 原始质量筛选条件。
    pub screen: litboard_research::discovery_live::Screen,
}

/// 独立检索草稿及结果。
#[derive(Default, Clone, Debug)]
pub struct DiscoveryView {
    /// 工作区是否打开。
    pub open: bool,
    /// 搜索中。
    pub busy: bool,
    /// 关键词。
    pub query: String,
    /// 来源标识。
    pub source: String,
    /// 起始年份。
    pub from: String,
    /// 截止年份。
    pub to: String,
    /// 筛选文献类型，空值不限制。
    pub document_type: String,
    /// 检索前指定期刊等级规则。
    pub journal_rank: String,
    /// 要求摘要。
    pub abstracts: bool,
    /// 结果与来源。
    pub rows: Vec<(ResearchWork, String)>,
    /// 查询状态。
    pub status: String,
    /// 本次检索的来源与扫描状态。
    pub routes: Vec<litboard_research::SourceFetchStatus>,
    /// 最近一次网络检索的条件。
    pub request: Option<SourceRequest>,
    /// 用户正在继续的来源。
    pub page_source: Option<litboard_research::DiscoverySource>,
    /// 用户主动粘贴的公开列表。
    pub page_text: String,
    /// 正在处理手工导入。
    pub importing_page: bool,
}

/// 显示查询及结果区。
pub(crate) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let lang = state.language;
    let view = &mut state.integrations.discovery;
    ui.column().fill().p(20).gap(12).children(|ui| {
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text(t(lang, "文献发现", "Discovery")).text_size(22).font_bold();
            ui.spacer();
            if ui.button(t(lang, "刷新调研库统计", "Refresh statistics")).outline().clicked() {
                actions.push(UiAction::Discovery(Action::Stats));
            }
            if ui.button(t(lang, "返回", "Back")).ghost().clicked() { view.open = false; }
        });
        controls(ui, view, lang, actions);
        let label = status(view, lang);
        ui.text(label).text_sm().muted().selectable();
        ui.scroll().fill().gap(12).children(|ui| {
            if !view.busy { source_hints(ui, view, lang, actions); }
            for (i, (work, source)) in view.rows.iter().enumerate() {
                result(ui, lang, work, source, i, actions);
            }
        });
    });
}

/// 选择来源、年份和摘要条件。
fn controls(ui: &mut Ui<'_>, v: &mut DiscoveryView, lang: UiLanguage, actions: &mut Vec<UiAction>) {
    if v.source.is_empty() { v.source = "auto".into(); }
    let sources = [("auto", t(lang,"多源搜索","Multi-source")), ("local",t(lang,"调研库","Local")),
        ("openalex","OpenAlex"), ("openalex_semantic",t(lang,"OpenAlex 语义检索","OpenAlex semantic")), ("crossref","Crossref"), ("arxiv","arXiv"), ("pubmed","PubMed"),
        ("preprints","Europe PMC"), ("semanticscholar","Semantic Scholar"), ("scopus","Scopus (Elsevier)"),
        ("pubscholar","PubScholar"), ("cnki",t(lang,"知网（CNKI）","CNKI")),
        ("wanfang",t(lang,"万方数据","Wanfang")), ("cqvip",t(lang,"维普（CQVIP）","CQVIP"))].map(|(k,v)| (k.to_owned(),v));
    ui.row().w_fill().gap(8).children(|ui| {
        ui.select(&mut v.source, &sources).w(190);
        ui.text_input(&mut v.query).placeholder(t(lang,"标题、作者或 DOI","Title, author or DOI")).w_fill();
        if v.busy {
            if ui.button(t(lang,"停止","Stop")).outline().clicked() { actions.push(UiAction::Discovery(Action::Cancel)); }
        } else if ui.button(t(lang,"检索","Search")).primary().clicked() {
            actions.push(UiAction::Discovery(Action::Search));
        }
    });
    if v.source != "local" { render_rank_filters(ui,v,lang); }
    ui.row().gap(8).items_center().children(|ui| {
        ui.text_input(&mut v.from).placeholder(t(lang,"起始年","From")).w(90);
        ui.text_input(&mut v.to).placeholder(t(lang,"截止年","To")).w(90);
        ui.checkbox(&mut v.abstracts, t(lang,"仅含摘要","With abstract"));
        if v.source == "openalex_semantic" {
            ui.text(t(lang,"仅向 OpenAlex 发送检索词或段落，最多 1500 字符", "Send up to 1,500 characters to OpenAlex only")).text_sm().muted();
        }
    });
}

/// 检索前可限定文献类型和期刊条件。
fn render_rank_filters(ui: &mut Ui<'_>, v: &mut DiscoveryView, lang: UiLanguage) {
    let kinds = [("", t(lang,"全部文献类型","All types")),("journal",t(lang,"期刊论文","Articles")),
        ("master",t(lang,"硕士论文","Master’s theses")),("doctoral",t(lang,"博士论文","Doctoral theses"))]
        .map(|(k,v)| (k.to_string(),v));
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.select(&mut v.document_type, &kinds).w(155);
        ui.text(t(lang,"期刊筛选","Journal filter")).text_sm();
        ui.text_input(&mut v.journal_rank).w_fill()
            .placeholder(t(lang,"选填，如 中科院1-2区、JCR Q1、IF>=5、北大核心","Optional, e.g. JCR Q1, CAS 1-2, IF>=5"));
    });
}

/// 显示文献摘要和操作。
fn result(ui: &mut Ui<'_>, lang: UiLanguage, w: &ResearchWork, source: &str, i: usize, actions: &mut Vec<UiAction>) {
    let bg = ui.theme().surface;
    let accent = ui.theme().accent;
    let authors = w.authors.iter().take(4).map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    let year = w.year.map(|y| y.to_string()).unwrap_or_default();
    ui.column().w_fill().p(16).gap(6).rounded(9).bg(bg).children(|ui| {
        ui.text(&w.title).font_semibold().text_size(17);
        if !w.rank_badge.is_empty() { ui.text(&w.rank_badge).font_semibold().text_sm().text_color(accent); }
        let fields = [authors, year, w.source_name.clone(), format!("{} {}", w.cited_by, t(lang,"次引用","citations"))];
        ui.text(fields.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")).muted().text_sm();
        ui.text(w.abstract_text.chars().take(260).collect::<String>()).text_sm();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(if source == "Local" { t(lang, "调研库", "Local") } else { source }).text_color(accent).text_sm().font_semibold();
            ui.spacer();
            if ui.button(t(lang,"构建引文图","Citation graph")).small().outline().clicked() {
                actions.push(UiAction::Discovery(Action::OpenCitationGraph(i)));
            }
            if ui.button(t(lang,"收藏到文献库","Save to library")).small().primary().clicked() {
                actions.push(UiAction::Discovery(Action::ImportToLibrary(i)));
            }
        });
    });
}

/// 展示中文来源状态和人工继续入口。
fn source_hints(ui: &mut Ui<'_>, view: &mut DiscoveryView, lang: UiLanguage, actions: &mut Vec<UiAction>) {
    for index in 0..view.routes.len() {
        let route = &view.routes[index];
        let source = route.source;
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(source_label(route, lang)).text_sm();
            if route.browser_url.is_some() && ui.button(t(lang,"打开官网","Open official site")).small().outline().clicked() {
                actions.push(UiAction::Discovery(Action::OpenSource(source)));
            }
            if route.browser_url.is_some() && litboard_research::chinese_page::supports(source)
                && ui.button(t(lang,"继续导入","Continue import")).small().clicked() {
                view.page_text.clear();
                view.page_source = Some(source);
            }
        });
        if view.page_source == Some(source) { page_input(ui, view, lang, source, actions); }
    }
}

/// 提示用户自行验证并明确提交公开题录。
fn page_input(ui: &mut Ui<'_>, view: &mut DiscoveryView, lang: UiLanguage,
    source: litboard_research::DiscoverySource, actions: &mut Vec<UiAction>) {
    let term = view.request.as_ref().map_or("", |r| r.query.query.as_str());
    ui.text(format!("{} · {term}", source.as_str())).text_sm();
    ui.text(t(lang,"在官网完成验证后，粘贴本次检索的公开结果区 HTML，或导入导出的 RIS/BibTeX 文件。",
        "After verifying on the site, paste the public results HTML for this search or import an exported RIS/BibTeX file.")).text_sm();
    ui.textarea(&mut view.page_text).w_fill().multiline(3);
    ui.row().gap(8).children(|ui| {
        if ui.button(t(lang,"导入本页","Import this page")).primary().clicked() {
            actions.push(UiAction::Discovery(Action::ContinueSource(source)));
        }
        if ui.button(t(lang,"导入题录文件","Import references")).clicked() {
            actions.push(UiAction::Discovery(Action::ImportReferences));
        }
        if ui.button(t(lang,"取消","Cancel")).clicked() {
            view.page_source = None;
            view.page_text.clear();
        }
    });
}

/// 将已扫描页与上游总数分别显示，未知量保留问号。
pub fn source_label(route: &litboard_research::SourceFetchStatus, lang: UiLanguage) -> String {
    use litboard_research::DiscoverySource::*;
    let name = match route.source {
        Cnki => t(lang,"知网","CNKI"), Wanfang => t(lang,"万方","Wanfang"),
        Cqvip => t(lang,"维普","CQVIP"), _ => route.source.as_str(),
    };
    let status = match route.outcome() {
        "manual_required" => t(lang,"需人工检索","Manual search required"),
        "verification_required" => t(lang,"请在官网验证","Verify on the official site"),
        "timeout" => t(lang,"请求超时","Timed out"),
        "failed" => t(lang,"检索失败","Search failed"),
        "empty" => t(lang,"无匹配","No matches"),
        "scan_limit" => t(lang,"扫描未完成","Incomplete scan"),
        _ if route.coverage.exhausted == Some(false) => t(lang,"部分结果","Partial results"),
        _ => t(lang,"已返回","Retrieved"),
    };
    if route.error.is_some() { return format!("{name} · {status}"); }
    let number = |n:Option<usize>| n.map_or("?".into(), |v| v.to_string());
    let c = &route.coverage;
    format!("{name} · {status} · {} {} · {}/{} {} · {} {}",number(c.pages_scanned),t(lang,"页","pages"),
        number(c.records_scanned),number(c.upstream_total),t(lang,"条已扫描","scanned"),route.count,t(lang,"条返回","returned"))
}

/// 切换语言时同步现有检索计数。
fn status(view: &DiscoveryView, lang: UiLanguage) -> String {
    if view.busy { return t(lang, "正在检索…", "Searching…").into(); }
    let n = view.rows.len();
    for suffix in ["条结果", "results", "result"] {
        if let Some(extra) = view.status.strip_prefix(&format!("{n} {suffix}")) {
            let unit = t(lang, "条结果", if n == 1 { "result" } else { "results" });
            return format!("{n} {unit}{extra}");
        }
    }
    view.status.clone()
}
