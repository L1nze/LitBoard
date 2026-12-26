//! LitBoard CPUI 纯界面层：仅消费状态投影并产出 `UiAction`，不触碰数据库与系统 IO。
//! 支持可拖拽分栏、文献拖拽归类动效、Winc 风格右键菜单与原生 Markdown 渲染。

#![forbid(unsafe_code)]

mod ai_panel;
mod ai_panel_composer;
pub mod ai_state;
mod center;
mod center_views;
mod citation_style_picker;
mod file_drop;
mod detail_edit_full;
mod dialogs;
pub use dialogs::JsonRestorePrompt;
mod dialogs_extra;
mod export_target;
pub use export_target::ExportTarget;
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
mod markdown_links;
pub use markdown_links::markdown_link;
mod markdown_math;
mod math_parser;
mod math_symbols;
pub use math_symbols::{is_table_line, is_table_sep, split_table_cells};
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
mod workspace_layout;
mod workspace_view;
mod workspace_note;
pub use workspace_note::{WorkspaceNoteView, WorkspaceNoteVersion};
mod library_tabs;
mod workspace_tabs;
mod workspace_actions;
pub use library_tabs::{ClosedWorkspaceTab, LibraryLocation, LibraryScroll, LibraryTabSnapshot, LibraryTabState, LibraryTabs};
pub use workspace_actions::WorkspaceAction;
pub use workspace_tabs::{TabDrop, WorkspaceLayoutSnapshot, WorkspaceTab, WorkspaceTabs};

use cpui::{IconName, Ui};
pub use governance_types::{
    AuthorGroupView, AuthorVariantItem, BulkEditDraft, BulkField, DedupeGroupView, DedupePaperItem, GovAction,
    GovernanceState, IssueItemView, PaperBatchChange, PaperBatchReview, PaperFieldEdits, PdfRenameSource,
    QueryCondRow, QueryField, QueryJoin, RelatedPaperView,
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
pub use right_panel::DETAIL_SECTION_KEYS;
pub use settings_actions::{
    SettingsAction, SyncConflictItemView, SyncDialogMode, SyncDialogsState,
};
pub use settings_state::{AiProviderView, SettingsTab, SettingsViewState};
pub use state::{PaperRowView, ReaderWorkbenchState, UiAction, UiViewState};
pub use state_actions::{FolderDropMode, SelectionAction};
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
    pub(crate) paper_ids: Vec<litboard_types::PaperId>,
    /// 拖动开始时的单选来源目录。
    pub(crate) source_folder: Option<String>,
    /// 文献标题（供悬浮跟随预览展示）。
    pub(crate) title: String,
}
/// 侧栏拖拽文件夹载荷（支持同级排序、嵌套子目录与移回根级）。
#[derive(Debug, Clone)]
pub(crate) struct DragFolder {
    /// 文件夹标识。
    pub(crate) folder_ids: Vec<String>,
}
/// 渲染当前工作区。
pub fn render_workspace(ui: &mut Ui<'_>, state: &mut UiViewState) -> Vec<UiAction> {
    let mut actions = Vec::new();
    if state.settings.theme_id == "auto" {
        state.theme_preset = if ui.theme().is_dark() { ThemePreset::ObsidianDark } else { ThemePreset::DEFAULT_LIGHT };
    }
    let palette = UiPalette { language: state.language, ..UiPalette::for_preset(state.theme_preset) };
    windows_shortcuts::reserve_tab_navigation(ui, state);
    render_workspace_body(ui, state, &palette, &mut actions);
    render_drag_preview(ui, &palette);
    workspace_view::render_drag_ghost(ui, &mut actions);
    dialogs::render_detail_drawer(ui, state, &palette, &mut actions);
    dialogs::render_dialogs(ui, state, &palette, &mut actions);
    workspace_view::render_tab_list(ui, state, &palette, &mut actions);
    windows_shortcuts::handle_windows_global_shortcuts(ui, state, &mut actions);
    actions
}
/// 在指针旁保留文献拖动预览。
fn render_drag_preview(ui: &mut Ui<'_>, palette: &UiPalette) {
    if let Some(drag) = ui.drag_payload::<DragPaper>().cloned() {
        ui.drag_preview(|ui| {
            ui.row().gap(6).items_center().children(|ui| {
                ui.icon(IconName::FileText).size(14).text_color(palette.accent_text);
                ui.column().gap(1).children(|ui| {
                    ui.text(if drag.paper_ids.len() > 1 { format!("{} {}", drag.paper_ids.len(), palette.t("篇文献", "papers")) } else { drag.title.clone() }).text_sm().font_semibold().truncate();
                    ui.text(palette.t("拖到标签栏、文件夹或回收站", "Drop on the tab strip, a folder, or Trash")).text_sm().muted();
                });
            });
        });
    }
}
/// 渲染可选顶部状态或深链提示条。
fn render_status_banner(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let Some(banner) = state.status_banner.clone() else { return };
    let show_reload = state.dirty || banner.contains("LITBOARD_CONFLICT");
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
            if show_reload && ui.button(palette.t("重新加载数据库", "Reload Library")).outline().small().clicked() {
                actions.push(UiAction::ReloadLibrary);
            }
            if ui.button("×").ghost().small().clicked() {
                state.status_banner = None;
            }
        });
}

/// 在两条常驻图标轨之间渲染正文。
fn render_workspace_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().fill().bg(palette.shell_bg).children(|ui| {
        topbar::render_winc_titlebar(ui, state, palette, actions);
        dialogs_extra::render_update_banner(ui, state, palette, actions);
        render_status_banner(ui, state, palette, actions);
        ui.row().fill().pb(8).children(|ui| {
            left_rail::render_left_action_rail(ui, state, palette, actions);
            workspace_layout::render_body(ui, state, palette, actions);
            right_panel::render_right_icon_rail(ui, state, palette, actions);
        });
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

    /// 解析二维分数、上下标和根号。
    #[test]
    fn latex_parser_builds_2d_frac_script_bigop_and_sqrt_ast() {
        let ast = parse_latex(r"\frac{T_{\text{old}}}{T_{\text{rust}}} + \sum_{i=1}^{N} \sqrt{x_i}");
        let MathNode::Seq(items) = ast else { panic!("expected Seq") };
        assert!(matches!(items[0], MathNode::Frac { .. }));
        assert!(matches!(items[2], MathNode::BigOp { ref sym, sup: Some(_), sub: Some(_) } if sym == "∑"));
        assert!(matches!(items[3], MathNode::Sqrt { .. }));
    }

    struct BannerApp {
        view: crate::UiViewState,
        actions: Vec<crate::UiAction>,
    }

    impl cpui::App for BannerApp {
        /// 渲染测试用状态提示条。
        fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
            let palette = crate::UiPalette { language: self.view.language, ..crate::UiPalette::for_preset(self.view.theme_preset) };
            crate::render_status_banner(ui, &mut self.view, &palette, &mut self.actions);
        }
    }

    /// 检查辅助树中是否存在指定文案。
    fn has_label(ctx: &cpui::Context, text: &str) -> bool {
        ctx.accessibility().nodes.iter().any(|(_, n)| {
            n.label().is_some_and(|l| l.contains(text)) || n.value().is_some_and(|v| v.contains(text))
        })
    }

    /// 冲突或脏状态提示条显示重载按钮。
    #[test]
    fn status_banner_shows_reload_button_only_on_conflict_or_dirty() {
        let mut ctx = cpui::Context::new(crate::litboard_light_theme());
        let mut target = cpui::Offscreen::new(900.0, 120.0, 1.0).unwrap();
        let mut app = BannerApp { view: crate::UiViewState::default(), actions: Vec::new() };
        app.view.status_banner = Some("普通提示".into());
        ctx.frame(&mut target, &mut app);
        assert!(!has_label(&ctx, "重新加载数据库"));
        app.view.status_banner = Some("移入回收站冲突 LITBOARD_CONFLICT".into());
        ctx.frame(&mut target, &mut app);
        assert!(has_label(&ctx, "重新加载数据库"));
        app.view.status_banner = Some("未保存修改".into());
        app.view.dirty = true;
        app.view.language = crate::UiLanguage::EnUs;
        ctx.frame(&mut target, &mut app);
        assert!(has_label(&ctx, "Reload Library"));
    }
}
