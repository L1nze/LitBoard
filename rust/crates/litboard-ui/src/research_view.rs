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
    /// 收藏结果。
    ImportToLibrary(usize),
    /// 打开引文图。
    OpenCitationGraph(usize),
    /// 刷新统计。
    Stats,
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
    /// 要求摘要。
    pub abstracts: bool,
    /// 结果与来源。
    pub rows: Vec<(ResearchWork, String)>,
    /// 查询状态。
    pub status: String,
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
        ("openalex","OpenAlex"), ("crossref","Crossref"), ("semanticscholar","Semantic Scholar"),
        ("pubscholar","PubScholar"), ("cnki","CNKI"), ("wanfang","Wanfang"), ("cqvip","CQVIP")].map(|(k,v)| (k.to_owned(),v));
    ui.row().w_fill().gap(8).children(|ui| {
        ui.select(&mut v.source, &sources).w(165);
        ui.text_input(&mut v.query).placeholder(t(lang,"标题、作者或 DOI","Title, author or DOI")).w_fill();
        if ui.button(t(lang,"检索","Search")).primary().disabled(v.busy).clicked() {
            actions.push(UiAction::Discovery(Action::Search));
        }
    });
    ui.row().gap(8).items_center().children(|ui| {
        ui.text_input(&mut v.from).placeholder(t(lang,"起始年","From")).w(90);
        ui.text_input(&mut v.to).placeholder(t(lang,"截止年","To")).w(90);
        ui.checkbox(&mut v.abstracts, t(lang,"仅含摘要","With abstract"));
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
