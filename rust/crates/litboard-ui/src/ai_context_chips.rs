//! AI 助手实时上下文胶囊条：展示当前文献、阅读页码与 PDF/EPUB 划选片段，支持逐个关闭或重新启用。

use crate::ai_state::AgentAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 选中文献上下文胶囊键名。
pub(crate) const CHIP_PAPER: &str = "paper";
/// 当前阅读页码上下文胶囊键名。
pub(crate) const CHIP_PAGE: &str = "page";
/// 当前划选文本上下文胶囊键名。
pub(crate) const CHIP_SELECTION: &str = "selection";

/// 单条实时上下文胶囊的数据描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveContextChip {
    /// 唯一键（`paper` / `page` / `selection`）。
    pub(crate) key: &'static str,
    /// 启用态展示文案。
    pub(crate) label: String,
    /// 静音态紧凑恢复按钮文案。
    pub(crate) muted_label: String,
    /// 当前是否已静音（用户关闭不随消息发送）。
    pub(crate) muted: bool,
}

/// 根据当前视图状态收集所有活跃上下文胶囊（文献、正在阅读页、已划选文本）。
pub(crate) fn collect_live_context_chips(state: &UiViewState) -> Vec<LiveContextChip> {
    let mut chips = Vec::new();
    let muted = &state.agent.muted_context_chips;
    if let Some(paper) = state.selected_paper() {
        let short_title = truncate_chars(&paper.title, 20);
        chips.push(LiveContextChip {
            key: CHIP_PAPER,
            label: format!("文献：{short_title}"),
            muted_label: "+ 文献".into(),
            muted: muted.contains(CHIP_PAPER),
        });
    }
    if let Some(tab) = active_reader_tab(state) {
        let page = tab.page_index + 1;
        chips.push(LiveContextChip {
            key: CHIP_PAGE,
            label: format!("正在阅读：第 {page} 页"),
            muted_label: format!("+ 第{page}页"),
            muted: muted.contains(CHIP_PAGE),
        });
        let excerpt = tab.excerpt_text.trim();
        if !excerpt.is_empty() {
            let snippet = truncate_chars(&excerpt.replace('\n', " "), 18);
            chips.push(LiveContextChip {
                key: CHIP_SELECTION,
                label: format!("已划选：第 {page} 页 · {snippet}"),
                muted_label: "+ 划选".into(),
                muted: muted.contains(CHIP_SELECTION),
            });
        }
    }
    chips
}

/// 渲染位于 AI 面板顶栏下方的紧凑实时上下文胶囊条（支持一键关闭或重新加入）。
pub(crate) fn render_context_chips(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let chips = collect_live_context_chips(state);
    if chips.is_empty() {
        return;
    }
    let border = ui.theme().border;
    ui.column().w_fill().px(10).py(6).gap(4).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            ui.icon(IconName::Layers).size(11).text_color(palette.text_secondary);
            ui.text("当前上下文").text_sm().muted();
            ui.spacer();
            let active_n = chips.iter().filter(|c| !c.muted).count();
            ui.text(format_args!("{active_n}/{} 已附带", chips.len())).text_sm().muted();
        });
        ui.flow().w_fill().gap(4).children(|ui| {
            for chip in &chips {
                render_single_chip(ui, chip, actions);
            }
        });
    });
}

/// 渲染单个上下文胶囊：启用态显示可关闭高亮胶囊，静音态显示紧凑恢复按钮。
fn render_single_chip(ui: &mut Ui<'_>, chip: &LiveContextChip, actions: &mut Vec<UiAction>) {
    if chip.muted {
        if ui
            .button(&chip.muted_label)
            .ghost()
            .small()
            .tooltip("点击重新附带该上下文发送给 AI")
            .clicked()
        {
            actions.push(UiAction::Agent(AgentAction::ToggleContextChip(chip.key.into())));
        }
    } else if ui.badge(&chip.label).primary().closable().closed() {
        actions.push(UiAction::Agent(AgentAction::ToggleContextChip(chip.key.into())));
    }
}

/// 返回当前激活的阅读器标签页只读引用。
fn active_reader_tab(state: &UiViewState) -> Option<&crate::reader_types::ReaderTabView> {
    let id = state.active_tab_id.as_deref()?;
    state.reader_tabs.iter().find(|t| t.id == id)
}

/// 按字符数安全截断长标题或划选摘要并附带省略号。
fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}
