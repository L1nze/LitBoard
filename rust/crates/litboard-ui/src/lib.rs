//! LitBoard CPUI 纯界面层：仅消费状态投影并产出 `UiAction`，不触碰数据库与系统 IO。
//! 支持可拖拽分栏、文献拖拽归类动效、Winc 风格右键菜单与原生 Markdown 渲染。

#![forbid(unsafe_code)]

mod ai_panel;
mod ai_panel_composer;
pub mod ai_state;
mod center;
mod center_views;
mod detail_edit_full;
mod dialogs;
mod dialogs_extra;
pub mod epub_reader;
mod governance_actions;
mod governance_bars;
mod governance_dialogs;
mod governance_extra;
mod governance_more;
pub mod governance_types;
mod graph_canvas;
pub mod graph_layout;
pub mod graph_types;
mod graph_view;
mod integration_dialogs;
mod integration_graph;
pub mod integration_state;
mod left_rail;
pub mod research_view;
mod markdown;
mod markdown_math;
mod math_parser;
mod math_symbols;
mod palette;
mod paper_row;
mod reader;
mod reader_panel;
mod reader_panel_notes;
pub mod reader_sidebar;
pub mod reader_types;
mod right_detail_meta;
mod right_detail_parts;
mod right_panel;
mod right_panels_extra;
pub mod settings_actions;
mod settings_ai_tab;
mod settings_cloud_prefs_tab;
mod settings_dialog;
mod settings_integrations_tab;
pub mod settings_state;
mod settings_tabs;
pub mod shortcuts_handler;
mod sidebar;
pub mod state;
mod state_actions;
pub mod state_types;
mod stats;
mod sync_dialogs;
pub mod theme;
mod theme_specs;
mod topbar;
pub mod windows_shortcuts;

use cpui::{IconName, Ui};
pub use governance_types::{
    AuthorGroupView, AuthorVariantItem, BulkEditDraft, DedupeGroupView, DedupePaperItem, GovAction,
    GovernanceState, IssueItemView, QueryCondRow, QueryField, QueryJoin, RelatedPaperView,
    SavedSearchItemView, build_query_expression,
};
pub use graph_layout::compute_graph_layout;
pub use graph_types::{CitationGraphViewState, GraphColorMode, GraphEdgeView, GraphNodeView};
pub use integration_state::{
    BridgeViewState, EnrichViewState, IntegrationAction, IntegrationViewState, WordDocView,
    WordStyleOption, WordViewState,
};
pub use reader_panel::render_reader_workbench_with_notes;
pub use reader_sidebar::{
    OutlineNodeView, PageThumbView, ReaderFindState, ReaderSidebarTab, render_reader_find_bar,
    render_reader_left_sidebar,
};
pub use reader_types::ReaderAction;
pub use settings_actions::{
    SettingsAction, SyncConflictItemView, SyncDialogMode, SyncDialogsState,
};
pub use settings_state::{AiProviderView, SettingsTab, SettingsViewState};
pub use state::{PaperRowView, ReaderWorkbenchState, UiAction, UiViewState};
pub use state_actions::FolderDropMode;
pub use state_types::{
    AddPaperDraft, AgentAction, AgentApprovalView, AgentAttachmentChipView, AgentGraphSummaryView,
    AgentMessageView, AgentPanelState, AgentPlanStepView, AgentPlanView, AgentProviderPresetView,
    AgentReasoningEffort, AgentSessionSummaryView, AgentToolCallView, CitationStyle,
    EditPaperDraft, EntityHitView, ExportFormat, FolderItemView, LibraryScope, LibraryStatsView,
    PaperAnnotationView, PaperAttachmentView, PaperNoteView, ReaderTabView, ResultViewMode,
    RightPanelTab, StatusFilter, TagSummaryView, YearBucketView,
};
pub use theme::{
    ThemePreset, UiAppearance, UiLanguage, UiPalette, install_translations, litboard_dark_theme,
    litboard_light_theme, theme_for_preset,
};
/// 跨栏拖拽文献载荷（从表格行拖放到左侧文件夹或回收站）。
#[derive(Debug, Clone)]
pub(crate) struct DragPaper {
    /// 文献标识。
    pub(crate) paper_id: litboard_types::PaperId,
    /// 文献标题（供悬浮跟随预览展示）。
    pub(crate) title: String,
}
/// 侧栏拖拽文件夹载荷（支持同级排序、嵌套子目录与移回根级）。
#[derive(Debug, Clone)]
pub(crate) struct DragFolder {
    /// 文件夹标识。
    pub(crate) folder_id: String,
    /// 文件夹名称。
    pub(crate) name: String,
}
/// 渲染当前工作区。
pub fn render_workspace(ui: &mut Ui<'_>, state: &mut UiViewState) -> Vec<UiAction> {
    let mut actions = Vec::new();
    let cpui_dark = ui.theme().is_dark();
    if state.theme_preset.is_dark() != cpui_dark {
        state.theme_preset = if cpui_dark { ThemePreset::ObsidianDark } else { ThemePreset::LinearLight };
    }
    let palette = UiPalette { language: state.language, ..UiPalette::for_preset(state.theme_preset) };
    windows_shortcuts::handle_windows_global_shortcuts(ui, state, &mut actions);
    ui.column().fill().bg(palette.shell_bg).children(|ui| {
        topbar::render_winc_titlebar(ui, state, &palette, &mut actions);
        dialogs_extra::render_update_banner(ui, state, &palette, &mut actions);
        render_status_banner(ui, state, &palette);
        ui.row().fill().pb(8).children(|ui| {
            left_rail::render_left_action_rail(ui, state, &palette, &mut actions);
            if state.graph_view.open {
                graph_view::render_citation_graph_view(ui, state, &palette, &mut actions);
            } else if state.integrations.discovery.open {
                research_view::render(ui, state, &mut actions);
            } else if state.active_tab_id.is_some() {
                reader::render_reader_view(ui, state, &palette, &mut actions);
            } else {
                render_library_workspace(ui, state, &palette, &mut actions);
            }
            right_panel::render_right_icon_rail(ui, state, &palette, &mut actions);
        });
    });
    render_drag_preview(ui, &palette);
    dialogs::render_detail_drawer(ui, state, &palette, &mut actions);
    dialogs::render_dialogs(ui, state, &palette, &mut actions);
    actions
}
/// 拖拽文献或文件夹时在指针旁绘制半透明跟随胶囊预览。
fn render_drag_preview(ui: &mut Ui<'_>, palette: &UiPalette) {
    if let Some(drag) = ui.drag_payload::<DragPaper>().cloned() {
        ui.drag_preview(|ui| {
            ui.row().gap(6).items_center().children(|ui| {
                ui.icon(IconName::FileText).size(14).text_color(palette.accent_text);
                ui.column().gap(1).children(|ui| {
                    ui.text(&drag.title).text_sm().font_semibold().truncate();
                    ui.text("松开以归入目标文件夹或回收站").text_sm().muted();
                });
            });
        });
        return;
    }
    if let Some(drag) = ui.drag_payload::<DragFolder>().cloned() {
        ui.drag_preview(|ui| {
            ui.row().gap(6).items_center().children(|ui| {
                ui.icon(IconName::Folder).size(14).text_color(palette.accent_text);
                ui.column().gap(1).children(|ui| {
                    ui.text(&drag.name).text_sm().font_semibold().truncate();
                    ui.text("拖动至行上/中/下调整排序或嵌套").text_sm().muted();
                });
            });
        });
    }
}
/// 渲染可选顶部状态或深链提示条。
fn render_status_banner(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let Some(banner) = state.status_banner.clone() else { return };
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .px(12)
        .py(4)
        .gap(8)
        .items_center()
        .bg(palette.accent_soft)
        .border(1, border)
        .children(|ui| {
            ui.text(banner).text_sm().text_color(palette.accent_text);
            ui.spacer();
            if ui.button("×").ghost().small().clicked() {
                state.status_banner = None;
            }
        });
}

/// 渲染文献库主三栏（左侧可调导航栏 + 中间矩阵 + 右侧可调多面板，最右图标轨由外层统一渲染）。
fn render_library_workspace(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    shortcuts_handler::handle_global_library_shortcuts(ui, state, actions);
    ui.row().fill().children(|ui| {
        if state.left_sidebar_collapsed {
            render_center_and_right(ui, state, palette, actions);
        } else {
            let mut left_w = state.left_sidebar_width;
            ui.resizable(&mut left_w)
                .min(184)
                .max(320)
                .first(|ui| sidebar::render_left_sidebar_body(ui, state, palette, actions))
                .second(|ui| render_center_and_right(ui, state, palette, actions));
            state.left_sidebar_width = left_w;
        }
    });
}

/// 渲染中间工作区与右侧可拖拽多面板组合。
fn render_center_and_right(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if state.right_sidebar_collapsed {
        render_center_column(ui, state, palette, actions);
        return;
    }
    let mut right_w = state.right_sidebar_width;
    ui.resizable(&mut right_w)
        .size_second()
        .min(280)
        .max(460)
        .first(|ui| render_center_column(ui, state, palette, actions))
        .second(|ui| right_panel::render_right_panel_body(ui, state, palette, actions));
    state.right_sidebar_width = right_w;
}

/// 渲染中间统计面板、筛选栏与文献矩阵悬浮磨砂卡片列（透明缝隙透出底层大气渐变）。
fn render_center_column(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().fill().px(8).gap(8).children(|ui| {
        stats::render_stats_row(ui, state, palette, actions);
        center::render_filter_bar(ui, state, palette, actions);
        center::render_table_card(ui, state, palette, actions);
    });
}

#[cfg(test)]
mod math_tests {
    use crate::math_parser::{MathNode, parse_latex};
    use crate::math_symbols::{InlineSeg, extract_math_block, split_inline_math};

    #[test]
    fn inline_math_matches_js_katex_boundary_rules() {
        // 金额 $5-$10 不误判为公式，严格对齐 js/markdown.js mathInline。
        assert_eq!(split_inline_math("价格 $5-$10 区间"), vec![InlineSeg::Prose("价格 $5-$10 区间")]);
        // 下划线与星号在公式内部保留，不被强调吞掉。
        assert_eq!(
            split_inline_math("计算 $x_1 + y_2 = \\alpha$ 与 \\(a * b\\)"),
            vec![
                InlineSeg::Prose("计算 "),
                InlineSeg::InlineMath("x_1 + y_2 = \\alpha"),
                InlineSeg::Prose(" 与 "),
                InlineSeg::InlineMath("a * b"),
            ]
        );
        // 代码反引号中的 $ 不触发公式；行内 $$...$$ 提取为 DisplayMath。
        assert_eq!(
            split_inline_math("代码 `$x$` 与 $$E=mc^2$$"),
            vec![InlineSeg::Prose("代码 `$x$` 与 "), InlineSeg::DisplayMath("E=mc^2")]
        );
    }

    #[test]
    fn block_math_supports_dollar_bracket_and_unclosed_fallback() {
        assert_eq!(extract_math_block(&["$$ a + b $$"], 0), Some(("a + b".into(), 1)));
        assert_eq!(extract_math_block(&["\\[", "x^2", "\\]"], 0), Some(("x^2".into(), 3)));
        assert_eq!(extract_math_block(&["$$", "unclosed"], 0), None);
    }

    #[test]
    fn latex_parser_builds_2d_frac_script_bigop_and_sqrt_ast() {
        let ast = parse_latex(r"\frac{T_{\text{old}}}{T_{\text{rust}}} + \sum_{i=1}^{N} \sqrt{x_i}");
        let MathNode::Seq(items) = ast else { panic!("expected Seq") };
        assert!(matches!(items[0], MathNode::Frac { .. }));
        assert!(matches!(items[2], MathNode::BigOp { ref sym, sup: Some(_), sub: Some(_) } if sym == "∑"));
        assert!(matches!(items[3], MathNode::Sqrt { .. }));
    }
}
