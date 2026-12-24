//! 文献详情中的出版链接与单篇补全入口。

use crate::governance_types::{GovAction, PaperBatchChange};
use crate::state::{PaperRowView, UiAction, UiViewState};
use cpui::{IconName, Ui};
use std::fmt::Write;

/// 在同一行放置出版链接和补全操作。
pub(super) fn render_publication_tools(ui: &mut Ui<'_>, state: &UiViewState, paper: &PaperRowView, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    let openalex = openalex_url(&paper.openalex_id);
    let doi = (!paper.doi.is_empty()).then(|| format!("https://doi.org/{}", encode(&paper.doi, true)));
    let scholar = (paper.title != "(无标题)" && !paper.title.trim().is_empty())
        .then(|| format!("https://scholar.google.com/scholar?q={}", encode(&paper.title, false)));
    let links = [
        ("DOI", doi.as_deref()), (palette.t("原始链接", "Source"), web_link(&paper.url)),
        (palette.t("开放获取全文", "Open access"), web_link(&paper.oa_url)), ("OpenAlex", openalex.as_deref()),
        (palette.t("Google 学术", "Google Scholar"), scholar.as_deref()),
    ];
    if paper.deleted && links.iter().all(|(_, url)| url.is_none()) { return; }
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.flow().w_fill().gap_x(5).gap_y(2).items_center().children(|ui| {
            for (label, url) in links {
                if let Some(url) = url && ui.button(label).link().small().tooltip(url).clicked() {
                    actions.push(UiAction::Governance(GovAction::OpenPaperWebLink(url.into())));
                }
            }
        });
        render_enrich(ui, state, paper, actions);
    });
}

/// 兼容 OpenAlex 的规范地址与简短文献键。
fn openalex_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let id = raw.strip_prefix("https://openalex.org/").or_else(|| raw.strip_prefix("http://openalex.org/")).unwrap_or(raw);
    let digits = id.strip_prefix(['W', 'w'])?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| format!("https://openalex.org/W{digits}"))
}

/// 只把网页链接作为可打开的来源显示。
fn web_link(raw: &str) -> Option<&str> {
    let value = raw.trim();
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")).then_some(value)
}

/// 编码地址路径或检索词，避免原标题进入其他参数。
fn encode(value: &str, keep_slash: bool) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || (keep_slash && byte == b'/') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// 详情只补全或重查当前文献。
fn render_enrich(ui: &mut Ui<'_>, state: &UiViewState, paper: &PaperRowView, actions: &mut Vec<UiAction>) {
    if paper.deleted {
        return;
    }
    let button = ui.button(crate::research_view::t(state.language, "补全", "Enrich")).icon(IconName::FileSearch).ghost().small().response();
    ui.dropdown_menu(&button).children(|ui| {
        for (label, force) in [(crate::research_view::t(state.language, "补全本篇…", "Fill missing metadata…"), false), (crate::research_view::t(state.language, "强制重查本篇…", "Force metadata refresh…"), true)] {
            if ui.menu_item(label).disabled(state.integrations.enrich.running).clicked() {
                actions.push(UiAction::Governance(GovAction::ReviewPaperChange {
                    ids: vec![paper.id.clone()], change: PaperBatchChange::Enrich { force },
                }));
            }
        }
    });
}
