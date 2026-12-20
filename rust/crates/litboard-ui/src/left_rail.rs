//! 左侧 42px 竖向功能与快捷设置图标轨（与右侧 42px 面板轨对称呼应，释放顶部标题栏全部高度给标签页）。

use crate::governance_types::GovAction;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ExportFormat;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 渲染最左 42px 竖向图标轨（顶部收起开关 + 核心文献操作 + 底部快捷设置簇）。
pub(crate) fn render_left_action_rail(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column()
        .w(42)
        .h_fill()
        .py(6)
        .gap(3)
        .items_center()
        .bg(palette.rail_bg)
        .children(|ui| {
            render_left_drawer_toggle(ui, state, palette, actions);
            rail_divider(ui, border);
            render_primary_action_icons(ui, state, palette, actions);
            rail_divider(ui, border);
            render_utility_action_icons(ui, state, palette, actions);
            ui.spacer();
            rail_divider(ui, border);
            render_quick_settings_icons(ui, state, palette, actions);
        });
    ui.row().w(1).h_fill().bg(border);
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
    if rail_icon_btn(ui, tip, icon, tip, false, false, palette) {
        actions.push(UiAction::ToggleLeftSidebar);
    }
}

/// 渲染核心业务操作图标组（添加、导入、补全、Word 引文、引文网络、浏览器扩展）。
fn render_primary_action_icons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if rail_icon_btn(ui, "添加", IconName::Plus, "添加文献（DOI / arXiv / 标题 / 手动）", true, false, palette) {
        state.add_dialog_open = true;
    }
    if rail_icon_btn(ui, "导入", IconName::FolderOpen, "导入 .bib / .ris / .pdf / .json 文件", false, false, palette) {
        actions.push(UiAction::RequestImportDialog);
    }
    render_enrich_rail_icon(ui, state, palette, actions);
    if rail_icon_btn(ui, "引文", IconName::Quote, "Word 写作（插引文 / 刷新 / 参考文献表）", state.integrations.word.open, false, palette) {
        actions.push(UiAction::Integration(IntegrationAction::OpenWordDialog));
    }
    if rail_icon_btn(ui, "网络", IconName::Share, "引文网络图（度 / PageRank / 关键桥 / 社区）", state.integrations.graph.open || state.graph_view.open, false, palette) {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    }
    let bridge_tip = if state.integrations.bridge.running {
        format!("浏览器扩展运行中：{}", state.integrations.bridge.endpoint)
    } else {
        "浏览器扩展：接收服务状态与令牌".into()
    };
    if rail_icon_btn(ui, "扩展", IconName::Package, &bridge_tip, state.integrations.bridge.running, false, palette) {
        state.bridge_dialog_open = true;
    }
}

/// 渲染一键补全 / 中断补全切换图标。
fn render_enrich_rail_icon(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let enrich = &state.integrations.enrich;
    if enrich.running {
        let tip = format!("补全中 {}/{}（点击中断并保留已补结果）", enrich.done, enrich.total);
        if rail_icon_btn(ui, "中断", IconName::Stop, &tip, true, false, palette) {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    } else if rail_icon_btn(ui, "补全", IconName::Sparkle, "一键补全缺失摘要、DOI、期刊与年份", false, false, palette) {
        actions.push(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    }
}

/// 渲染撤销、重做、导出与治理菜单、更多操作菜单图标。
fn render_utility_action_icons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if rail_icon_btn(ui, "撤销", IconName::Undo, "撤销 (Ctrl+Z)", false, !state.can_undo, palette) {
        actions.push(UiAction::Undo);
    }
    if rail_icon_btn(ui, "重做", IconName::Redo, "重做 (Ctrl+Y)", false, !state.can_redo, palette) {
        actions.push(UiAction::Redo);
    }
    render_export_menu_icon(ui, state, palette, actions);
    render_more_menu_icon(ui, state, palette, actions);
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
        .children(|ui| ui.button("导出").icon(IconName::Upload).icon_only().ghost().small().tooltip("导出数据与文献库治理工具").response());
    ui.key("left-rail-export-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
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
        });
    });
}

/// 渲染更多操作下拉菜单按钮（粘贴 BibTeX / 导入文件夹 / 引文 / 期刊分区 / bibkey / 快捷键）。
fn render_more_menu_icon(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let resp = ui
        .row().size(30, 30).center().rounded(7)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button("更多").icon(IconName::More).icon_only().ghost().small().tooltip("更多操作（粘贴 BibTeX / 文件夹导入 / 快捷键）").response());
    ui.key("left-rail-more-menu", |ui| {
        ui.dropdown_menu(&resp).children(|ui| {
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
            if ui.menu_item("载入示例数据").icon(IconName::Sparkle).clicked() {
                actions.push(UiAction::LoadDemoData);
            }
        });
    });
}

/// 渲染底部快捷设置图标簇（通知中心、云同步、检查更新、切换主题、设置中心）。
fn render_quick_settings_icons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let issue_n = state.gov.issues.len();
    let bell_tip = if issue_n == 0 { "通知中心（暂无错误或警告）".into() } else { format!("通知中心（{issue_n} 条最近记录）") };
    if rail_icon_btn(ui, "通知", IconName::Bell, &bell_tip, issue_n > 0, false, palette) {
        state.gov.issues_open = true;
    }
    if rail_icon_btn(ui, "同步", IconName::Sync, &state.sync_status, false, false, palette) {
        actions.push(UiAction::TriggerSyncCheck);
    }
    if let Some(url) = &state.integrations.update_release_url {
        let tip = format!("{}（点击打开 GitHub 下载页：{url}）", state.update_status_text);
        if rail_icon_btn(ui, "更新", IconName::ExternalLink, &tip, true, false, palette) {
            actions.push(UiAction::Integration(IntegrationAction::OpenUpdateReleaseUrl));
        }
    } else {
        let tip = format!("检查更新（{}）", state.update_status_text);
        if rail_icon_btn(ui, "更新", IconName::Refresh, &tip, false, false, palette) {
            actions.push(UiAction::CheckUpdates);
        }
    }
    let theme_icon = if state.theme_preset.is_dark() { IconName::Moon } else { IconName::Sun };
    let theme_tip = format!("切换主题（当前：{}）", state.theme_preset.label());
    if rail_icon_btn(ui, "主题", theme_icon, &theme_tip, false, false, palette) {
        actions.push(UiAction::CycleThemePreset);
    }
    if rail_icon_btn(ui, "设置", IconName::Settings, "设置中心", state.settings_open, false, palette) {
        actions.push(UiAction::OpenSettings);
    }
}

/// 绘制统一尺寸（30×30）的侧轨图标按钮，与右侧轨保持一致手感。
fn rail_icon_btn(
    ui: &mut Ui<'_>,
    label: &str,
    icon: IconName,
    tip: &str,
    active: bool,
    disabled: bool,
    palette: &UiPalette,
) -> bool {
    let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    ui.row()
        .size(30, 30)
        .center()
        .rounded(7)
        .bg(bg)
        .hover(|s| s.bg(palette.surface_2))
        .active(|s| s.opacity(0.84))
        .children(|ui| {
            ui.button(label)
                .icon(icon)
                .icon_only()
                .ghost()
                .small()
                .disabled(disabled)
                .tooltip(tip)
                .clicked()
        })
}

/// 绘制 20×1 细分割线以区分左侧轨的功能组。
fn rail_divider(ui: &mut Ui<'_>, border: Color) {
    ui.row().w(20).h(1).my(2).bg(border);
}
