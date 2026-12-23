//! 左侧 42px 竖向核心工作流与快捷设置图标轨（疏朗克制，与右侧 42px 面板轨左右对称）。

use crate::research_view::t;
use crate::governance_types::GovAction;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ExportFormat;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 渲染左侧操作栏。
pub(crate) fn render_left_action_rail(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(42).h_fill().py(4).gap(5).items_center().children(|ui| {
        render_left_drawer_toggle(ui, state, palette, actions);
        rail_divider(ui, border);
        let label = t(state.language, "文献发现", "Discovery");
        if rail_icon_btn(ui, label, IconName::Search, label, state.integrations.discovery.open, palette) {
            state.integrations.discovery.open = !state.integrations.discovery.open;
            state.graph_view.open = false;
        }
        render_workflow_icons(ui, state, palette, actions);
        ui.spacer();
        rail_divider(ui, border);
        render_bottom_tools_and_settings(ui, state, palette, actions);
    });
}

/// 渲染顶部左侧栏收起/展开开关（与右侧轨顶部 `PanelRight` 按钮左右对称）。
fn render_left_drawer_toggle(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let (icon, tip) = if state.left_sidebar_collapsed {
        (IconName::SidebarCollapsed, "展开左侧文献库")
    } else {
        (IconName::Sidebar, "收起左侧文献库")
    };
    if rail_icon_btn(ui, tip, icon, tip, false, palette) {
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
    if rail_icon_btn(ui, t(state.language, "添加", "Add"), IconName::Plus, "添加文献（DOI / arXiv / 标题 / 手动）", true, palette) {
        state.add_dialog_open = true;
    }
    enrich_button(ui, state, palette, actions);
    if rail_icon_btn(ui, t(state.language, "引文", "Citations"), IconName::Quote, "Word 写作（插引文 / 刷新 / 参考文献表）", state.integrations.word.open, palette) {
        actions.push(UiAction::Integration(IntegrationAction::OpenWordDialog));
    }
    if rail_icon_btn(ui, t(state.language, "网络", "Graph"), IconName::Share, "引文网络图（度 / PageRank / 关键桥 / 社区）", state.integrations.graph.open || state.graph_view.open, palette) {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    }
    let bridge_tip = if state.integrations.bridge.running {
        format!("浏览器扩展运行中：{}", state.integrations.bridge.endpoint)
    } else {
        "浏览器扩展：接收服务状态与令牌".into()
    };
    if rail_icon_btn(ui, t(state.language, "扩展", "Extension"), IconName::Package, &bridge_tip, state.integrations.bridge.running, palette) {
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
        let tip = format!("{}（点击打开更新说明与校验下载）", state.update_status_text);
        let clicked = ui.row().size(30, 30).center().rounded(8).bg(palette.amber_soft).border(1, palette.amber_text.alpha(0.55))
            .hover(|s| s.opacity(0.9)).children(|ui| {
                ui.column().absolute().top(3).right(3).w(7).h(7).rounded(999).bg(Color::hex(0xEF4444));
                ui.button(t(state.language, "更新", "Updates")).icon(IconName::Download).icon_only().ghost().small().tooltip(&tip).clicked()
            });
        if clicked { state.integrations.update_open = true; }
    } else {
        let tip = format!("检查更新（{}）", state.update_status_text);
        if rail_icon_btn(ui, t(state.language, "更新", "Updates"), IconName::Refresh, &tip, false, palette) {
            actions.push(UiAction::CheckUpdates);
        }
    }
    if rail_icon_btn(ui, t(state.language, "设置", "Settings"), IconName::Settings, t(state.language, "设置中心", "Settings"), state.settings_open, palette) {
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
    let resp = ui
        .row().size(30, 30).center().rounded(7)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button(t(state.language, "导出", "Export")).icon(IconName::Upload).icon_only().ghost().small().tooltip("导出数据与文献库治理工具").response());
    ui.key("left-rail-export-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
            export_items(ui, state, actions);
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
    let resp = ui
        .row().size(30, 30).center().rounded(7)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button(t(state.language, "更多", "More")).icon(IconName::More).icon_only().ghost().small().tooltip("更多操作（粘贴 BibTeX / 文件夹导入 / 快捷键）").response());
    ui.key("left-rail-more-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
            more_items(ui, state, actions);
        });
    });
}

/// 绘制统一尺寸（30×30）的侧轨磨砂图标按钮（激活态呈现半透明玻璃质感 + 微光边缘）。
fn rail_icon_btn(ui: &mut Ui<'_>, label: &str, icon: IconName, tip: &str, active: bool, palette: &UiPalette) -> bool {
    let bg = if active { palette.glass_panel } else { Color::hex(0).alpha(0.0) };
    let rim = if active { palette.glass_rim } else { Color::hex(0).alpha(0.0) };
    ui.row().size(30, 30).center().rounded(8).bg(bg).border(1, rim)
        .hover(|s| s.bg(palette.glass_sidebar)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button(label).icon(icon).icon_only().ghost().small().tooltip(tip).clicked())
}

/// 绘制 20×1 细分割线以区分左侧轨的功能组。
fn rail_divider(ui: &mut Ui<'_>, border: Color) {
    ui.row().w(20).h(1).my(2).bg(border);
}

/// 渲染更多菜单。
fn more_items(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if ui.menu_item("粘贴 BibTeX").icon(IconName::FileText).clicked() {
        state.paste_dialog_open = true;
    }
    if ui.menu_item("导入文件夹…").icon(IconName::FolderPlus).clicked() {
        actions.push(UiAction::RequestImportFolderDialog);
    }
    if ui.menu_item("生成学术引用…").icon(IconName::Quote).clicked() {
        state.cite_dialog_open = true;
    }
    if ui.menu_item("查询选中文献期刊分区").icon(IconName::Sparkle).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::QuerySelectedJournalRank));
    }
    if ui.menu_item("按 bibkey 检索…").icon(IconName::Key).clicked() {
        state.gov.bibkey_search_open = true;
    }
    if ui.menu_item("键盘快捷键").icon(IconName::Keyboard).clicked() {
        state.gov.shortcuts_open = true;
    }
    ui.menu_separator();
    if ui.menu_item(t(state.language, "载入示例数据", "Load sample library")).icon(IconName::Sparkle).clicked() {
        actions.push(UiAction::LoadDemoData);
    }
}

/// 渲染导出与整理菜单。
fn export_items(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if ui.menu_item("导出 BibTeX / RIS / JSON…").icon(IconName::Upload).clicked() {
        state.export_dialog_open = true;
        actions.push(UiAction::SelectExportFormat(state.export_format));
    }
    if ui.menu_item("导出 CSV（Excel 兼容）…").icon(IconName::Table).clicked() {
        state.export_dialog_open = true;
        state.export_format = ExportFormat::Csv;
        actions.push(UiAction::SelectExportFormat(ExportFormat::Csv));
    }
    if ui.menu_item("导出 Word（可刷新引文 .docx）…").icon(IconName::FileText).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::RequestExportWordDocx));
    }
    ui.menu_separator();
    if ui.menu_item("库内查重与合并…").icon(IconName::GitMerge).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenDedupe));
    }
    if ui.menu_item("作者合并…").icon(IconName::Users).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenAuthorMerge));
    }
    if ui.menu_item("标签管理…").icon(IconName::Tag).clicked() {
        actions.push(UiAction::Governance(GovAction::OpenTagManager));
    }
    ui.menu_separator();
    if ui.menu_item("清空全部数据…").icon(IconName::Trash).danger().clicked() {
        state.gov.clear_all_open = true;
    }
}

/// 切换批量补全。
fn enrich_button(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let enrich = &state.integrations.enrich;
    if enrich.running {
        let tip = format!("补全中 {}/{}（点击中断并保留已补结果）", enrich.done, enrich.total);
        if rail_icon_btn(ui, "中断", IconName::Stop, &tip, true, palette) {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    } else if rail_icon_btn(ui, t(state.language, "补全", "Enrich"), IconName::Sparkle, "一键补全缺失摘要、DOI、期刊与年份", false, palette) {
        actions.push(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    }
}
