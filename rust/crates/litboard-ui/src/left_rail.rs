//! 左侧工具轨，提供文献操作、工具菜单和设置入口。

use crate::research_view::t;
use crate::governance_types::{GovAction, PaperBatchChange};
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ExportFormat;
use crate::theme::{UiPalette, rail_button};
use crate::workspace_layout::RAIL_WIDTH;
use cpui::{Color, IconName, Ui};

/// 渲染左侧操作栏。
pub(crate) fn render_left_action_rail(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(RAIL_WIDTH).h_fill().py(4).gap(5).items_center().children(|ui| {
        render_left_drawer_toggle(ui, state, palette, actions);
        rail_divider(ui, border);
        let label = t(state.language, "文献发现", "Discovery");
        if rail_button(ui, "discovery", label, IconName::Search, label, state.integrations.discovery.open, palette).clicked() {
            state.integrations.discovery.open = !state.integrations.discovery.open;
            state.graph_view.open = false;
        }
        render_workflow_icons(ui, state, palette, actions);
        if state.integrations.folder_import_running && rail_button(ui, "folder-import", palette.t("取消目录导入", "Cancel folder import"), IconName::Stop, palette.t("取消目录导入（保留已提交文献）", "Cancel folder import and keep imported papers"), true, palette).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::CancelFolderImport));
        }
        ui.spacer();
        rail_divider(ui, border);
        render_bottom_tools_and_settings(ui, state, palette, actions);
    });
}

/// 切换左侧文献库导航栏。
fn render_left_drawer_toggle(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let (icon, tip) = if state.left_sidebar_collapsed {
        (IconName::SidebarCollapsed, palette.t("展开左侧文献库", "Show library sidebar"))
    } else {
        (IconName::Sidebar, palette.t("收起左侧文献库", "Hide library sidebar"))
    };
    if rail_button(ui, "library-sidebar", tip, icon, tip, !state.left_sidebar_collapsed, palette).clicked() {
        actions.push(UiAction::ToggleLeftSidebar);
    }
}

/// 渲染文献操作入口。
fn render_workflow_icons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if rail_button(ui, "add-paper", t(state.language, "添加", "Add"), IconName::Plus, palette.t("添加文献（DOI / arXiv / 标题 / 手动）", "Add a paper by DOI, arXiv, title, or manually"), state.add_dialog_open, palette).clicked() {
        state.add_dialog_open = true;
    }
    enrich_button(ui, state, palette, actions);
    if rail_button(ui, "citations", t(state.language, "引文", "Citations"), IconName::Quote, palette.t("Word 写作（插引文 / 刷新 / 参考文献表）", "Word: insert or refresh citations and bibliography"), state.integrations.word.open, palette).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenWordDialog));
    }
    if rail_button(ui, "graph", t(state.language, "网络", "Graph"), IconName::Share, palette.t("引文网络图（度 / PageRank / 关键桥 / 社区）", "Citation graph: degree, PageRank, bridges, and communities"), state.integrations.graph.open || state.graph_view.open, palette).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    }
    let bridge_tip = if state.integrations.bridge.running {
        format!("{} {}", palette.t("浏览器扩展运行中：", "Browser extension running:"), state.integrations.bridge.endpoint)
    } else {
        palette.t("浏览器扩展：接收服务状态与令牌", "Browser extension service and token").into()
    };
    if rail_button(ui, "extension", t(state.language, "扩展", "Extension"), IconName::Package, &bridge_tip, state.integrations.bridge.running, palette).clicked() {
        state.bridge_dialog_open = true;
    }
}

/// 渲染设置和更新入口。
fn render_bottom_tools_and_settings(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_export_menu_icon(ui, state, palette, actions);
    render_more_menu_icon(ui, state, palette, actions);
    if state.integrations.update_available_version.is_some() {
        let tip = format!("{} · {}", state.update_status_text, palette.t("点击打开更新说明与校验下载", "Open release notes and verified download"));
        let clicked = ui.row().size(30, 30).center().rounded(8).bg(palette.amber_soft).border(1, palette.amber_text.alpha(0.55))
            .hover(|s| s.opacity(0.9)).children(|ui| {
                ui.column().absolute().top(3).right(3).w(7).h(7).rounded(999).bg(Color::hex(0xEF4444));
                ui.button(t(state.language, "更新", "Updates")).icon(IconName::Download).icon_only().ghost().small().tooltip(&tip).clicked()
            });
        if clicked { state.integrations.update_open = true; }
    } else {
        let tip = format!("{} ({})", palette.t("检查更新", "Check for updates"), state.update_status_text);
        if rail_button(ui, "check-update", palette.t("检查更新", "Check for updates"), IconName::Refresh, &tip, false, palette).clicked() {
            actions.push(UiAction::CheckUpdates);
        }
    }
    if rail_button(ui, "settings", t(state.language, "设置", "Settings"), IconName::Settings, t(state.language, "设置中心", "Settings"), state.settings_open, palette).clicked() {
        actions.push(UiAction::OpenSettings);
    }
}

/// 渲染导出与文献库治理下拉菜单按钮。
fn render_export_menu_icon(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let resp = rail_button(ui, "export", t(state.language, "导出", "Export"), IconName::Upload,
        palette.t("导出数据与文献库治理工具", "Export data and manage the library"), false, palette);
    ui.key("left-rail-export-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
            export_items(ui, state, palette, actions);
        });
    });
}

/// 渲染更多操作入口。
fn render_more_menu_icon(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let resp = rail_button(ui, "more", t(state.language, "更多", "More"), IconName::More,
        palette.t("更多操作（粘贴 BibTeX / 文件夹导入 / 快捷键）", "More actions: paste BibTeX, import folders, and view shortcuts"), false, palette);
    ui.key("left-rail-more-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
            more_items(ui, state, palette, actions);
        });
    });
}

/// 绘制 20×1 细分割线以区分左侧轨的功能组。
fn rail_divider(ui: &mut Ui<'_>, border: Color) {
    ui.row().w(20).h(1).my(2).bg(border);
}

/// 渲染更多菜单。
fn more_items(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.menu_item(palette.t("粘贴 BibTeX", "Paste BibTeX")).icon(IconName::FileText).clicked() {
        state.paste_dialog_open = true;
    }
    if ui.menu_item(palette.t("导入文件夹…", "Import folder…")).icon(IconName::FolderPlus).clicked() {
        actions.push(UiAction::RequestImportFolderDialog);
    }
    if ui.menu_item(palette.t("生成学术引用…", "Generate citation…")).icon(IconName::Quote).clicked() {
        state.cite_dialog_open = true;
    }
    more_enrich_items(ui, state.integrations.enrich.running, palette, actions);
    if ui.menu_item(palette.t("按 bibkey 检索…", "Find by BibTeX key…")).icon(IconName::Key).clicked() {
        state.gov.bibkey_search_open = true;
    }
    if ui.menu_item(palette.t("键盘快捷键", "Keyboard shortcuts")).icon(IconName::Keyboard).clicked() {
        state.gov.shortcuts_open = true;
    }
    ui.menu_separator();
    if ui.menu_item(t(state.language, "载入示例数据", "Load sample library")).icon(IconName::Sparkle).clicked() {
        actions.push(UiAction::LoadDemoData);
    }
}

/// 提供全库待补重查和分区查询入口。
fn more_enrich_items(ui: &mut Ui<'_>, running: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.menu_item(palette.t("强制重查全库待补文献…", "Retry enrichment for all incomplete papers…")).icon(IconName::FileSearch).disabled(running).clicked() {
        actions.push(UiAction::Governance(GovAction::ReviewPaperChange {
            ids: Vec::new(), change: PaperBatchChange::ForceAllEnrich,
        }));
    }
    if ui.menu_item(palette.t("查询选中文献期刊分区", "Check journal ranking for selection")).icon(IconName::Sparkle).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::QuerySelectedJournalRank));
    }
    if ui.menu_item(palette.t("补查当前列表期刊分区", "Check journal rankings for current results")).disabled(running).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::RefreshVisibleRanks));
    }
}

/// 渲染导出与整理菜单。
fn export_items(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.menu_item(palette.t("导出 BibTeX / RIS / JSON…", "Export BibTeX / RIS / JSON…")).icon(IconName::Upload).clicked() {
        state.export_target = crate::ExportTarget::Library;
        state.export_dialog_open = true;
        actions.push(UiAction::SelectExportFormat(state.export_format));
    }
    if ui.menu_item(palette.t("导出 CSV（Excel 兼容）…", "Export CSV (Excel)…")).icon(IconName::Table).clicked() {
        state.export_target = crate::ExportTarget::Library;
        state.export_dialog_open = true;
        state.export_format = ExportFormat::Csv;
        actions.push(UiAction::SelectExportFormat(ExportFormat::Csv));
    }
    if ui.menu_item(palette.t("导出 Word（可刷新引文 .docx）…", "Export Word (.docx with refreshable citations)…")).icon(IconName::FileText).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::RequestExportWordDocx));
    }
    ui.menu_separator();
    if ui.menu_item(palette.t("库内查重与合并…", "Find and merge duplicates…")).icon(IconName::GitMerge).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenDedupe));
    }
    if ui.menu_item(palette.t("作者合并…", "Merge authors…")).icon(IconName::Users).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenAuthorMerge));
    }
    if ui.menu_item(palette.t("标签管理…", "Manage tags…")).icon(IconName::Tag).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenTagManager));
    }
    ui.menu_separator();
    if ui.menu_item(palette.t("清空全部数据…", "Clear all data…")).icon(IconName::Trash).danger().clicked() {
        state.gov.clear_all_open = true;
    }
}

/// 切换批量补全。
fn enrich_button(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let enrich = &state.integrations.enrich;
    if enrich.running {
        let label = if enrich.paused { palette.t("继续补全", "Resume enrichment") } else { palette.t("暂停补全", "Pause enrichment") };
        let tip = format!("{label} · {}/{}", enrich.done, enrich.total);
        if rail_button(ui, "enrich", label, IconName::Sparkle, &tip, !enrich.paused, palette).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::ToggleEnrichPause));
        }
        let tip = format!("{} {}/{}", palette.t("中断补全并保留已补结果", "Stop enrichment and keep completed results"), enrich.done, enrich.total);
        if rail_button(ui, "stop-enrichment", palette.t("中断", "Stop"), IconName::Stop, &tip, true, palette).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    } else if rail_button(ui, "enrich", t(state.language, "补全", "Enrich"), IconName::Sparkle, palette.t("一键补全缺失摘要、DOI、期刊与年份", "Fill missing abstracts, DOIs, venues, and years"), false, palette).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    }
}
