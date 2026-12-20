//! 顶部紧凑工具栏（44px，静谧无框工艺，仅「添加」为实心主按钮）与 Zotero 式 30px 标签条。
//! 严格对齐 Electron 发布版 `index.html` 与 `css/style.css` 的布局与文案节奏。

use crate::governance_types::GovAction;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ExportFormat;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};

/// 渲染 44px 紧凑顶栏（无边框拖拽标题栏 + 静谧无框按钮工艺 + 自绘窗口控制钮）。
pub(crate) fn render_topbar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .h(44)
        .pl(14)
        .pr(0)
        .gap(8)
        .items_center()
        .bg(palette.topbar_bg)
        .border(1, border)
        .drag_window()
        .children(|ui| {
            render_brand_group(ui, state, actions);
            render_primary_actions(ui, state, actions);
            ui.spacer();
            render_right_controls(ui, state, actions);
            render_window_controls(ui, palette);
        });
}

/// 渲染版本号、检查更新与发现新版时的手动下载入口（常态无框无底色）。
fn render_brand_group(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.text("v0.2").text_sm().muted();
    if let Some(url) = &state.integrations.update_release_url {
        if ui
            .button(&state.update_status_text)
            .icon(IconName::ExternalLink)
            .outline()
            .small()
            .tooltip(format!("打开 GitHub Release 下载页：{url}"))
            .clicked()
        {
            actions.push(UiAction::Integration(IntegrationAction::OpenUpdateReleaseUrl));
        }
    } else if ui
        .button("检查更新")
        .icon(IconName::Refresh)
        .ghost()
        .small()
        .tooltip(&state.update_status_text)
        .clicked()
    {
        actions.push(UiAction::CheckUpdates);
    }
}

/// 渲染顶栏左侧核心动作（仅「添加」为实心主色按钮，其余常态静谧无框）。
fn render_primary_actions(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("导入文件").icon(IconName::FolderOpen).ghost().small().tooltip("导入 .bib / .ris / .pdf / .json 文件").clicked() {
        actions.push(UiAction::RequestImportDialog);
    }
    if ui.button("添加").icon(IconName::Plus).primary().small().tooltip("按 DOI / arXiv / 标题联网添加或手动录入").clicked() {
        state.add_dialog_open = true;
    }
    render_enrich_button_group(ui, state, actions);
    if ui.button("插入引文").icon(IconName::Quote).ghost().small().tooltip("Word 写作（COM 自动化插引文/刷新/参考文献表）").clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenWordDialog));
    }
    if ui.button("引文网络").icon(IconName::Share).ghost().small().tooltip("引文网络图（度 / PageRank / 关键桥 / 社区）").clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    }
    let bridge_tip = if state.integrations.bridge.running {
        format!("浏览器扩展运行中：{}", state.integrations.bridge.endpoint)
    } else {
        "浏览器扩展：接收服务状态与令牌".into()
    };
    if ui.button("浏览器扩展").icon(IconName::Package).ghost().small().tooltip(bridge_tip).clicked() {
        state.bridge_dialog_open = true;
    }
}

/// 渲染顶栏一键补全按钮及运行时的实时进度与「中断补全」控件。
fn render_enrich_button_group(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let enrich = &state.integrations.enrich;
    if enrich.running {
        ui.text(format_args!("补全 {}/{}", enrich.done, enrich.total)).text_sm().muted();
        if ui.button("中断补全").icon(IconName::Stop).outline().small().tooltip("中止批量补全并保留已补全结果").clicked() {
            actions.push(UiAction::Integration(IntegrationAction::CancelBatchEnrich));
        }
    } else if ui.button("一键补全").icon(IconName::Sparkle).ghost().small().tooltip("后台批量补全缺失的摘要、DOI、期刊与年份").clicked() {
        actions.push(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    }
}

/// 渲染顶栏右侧工具簇（撤销/重做/通知中心/导出与治理菜单 | 同步/主题/设置 | 更多）。
fn render_right_controls(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("撤销").icon(IconName::Undo).icon_only().ghost().small().disabled(!state.can_undo).tooltip("撤销 (Ctrl+Z)").clicked() {
        actions.push(UiAction::Undo);
    }
    if ui.button("重做").icon(IconName::Redo).icon_only().ghost().small().disabled(!state.can_redo).tooltip("重做 (Ctrl+Y)").clicked() {
        actions.push(UiAction::Redo);
    }
    let issue_n = state.gov.issues.len();
    let bell_tip = if issue_n == 0 { "通知中心（暂无错误或警告）".into() } else { format!("通知中心（{issue_n} 条最近记录）") };
    if ui.button("通知").icon(IconName::Bell).icon_only().ghost().small().tooltip(bell_tip).clicked() {
        state.gov.issues_open = true;
    }
    render_export_and_gov_menu(ui, state, actions);
    ui.vertical_separator();
    if ui.button("同步").icon(IconName::Sync).icon_only().ghost().small().tooltip(&state.sync_status).clicked() {
        actions.push(UiAction::TriggerSyncCheck);
    }
    let theme_icon = if state.theme_preset.is_dark() { IconName::Moon } else { IconName::Sun };
    let theme_tip = format!("切换主题（当前：{}）", state.theme_preset.label());
    if ui.button("主题").icon(theme_icon).icon_only().ghost().small().tooltip(theme_tip).clicked() {
        actions.push(UiAction::CycleThemePreset);
    }
    if ui.button("设置").icon(IconName::Settings).icon_only().ghost().small().tooltip("设置").clicked() {
        actions.push(UiAction::OpenSettings);
    }
    ui.vertical_separator();
    render_more_menu(ui, state, actions);
}

/// 渲染导出与文献库治理下拉菜单（BibTeX/RIS/CSV/JSON 导出 + 查重/作者合并/标签管理）。
fn render_export_and_gov_menu(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let export_btn = ui.button("导出").icon(IconName::Upload).ghost().small().tooltip("导出数据与文献库治理工具").response();
    ui.key("topbar-export-menu", |ui| {
        ui.dropdown_menu(&export_btn).children(|ui| {
            if ui.menu_item("导出 BibTeX / RIS / JSON…").icon(IconName::Upload).clicked() {
                state.export_dialog_open = true;
                actions.push(UiAction::SelectExportFormat(state.export_format));
            }
            if ui.menu_item("导出 CSV（Excel 兼容）…").icon(IconName::Table).clicked() {
                state.export_dialog_open = true;
                state.export_format = ExportFormat::Csv;
                actions.push(UiAction::SelectExportFormat(ExportFormat::Csv));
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
        });
    });
}

/// 渲染顶栏最右「更多」菜单（粘贴 BibTeX / 导入文件夹 / 快捷键 / 示例数据）。
fn render_more_menu(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let more_btn = ui.button("更多").icon(IconName::More).icon_only().ghost().small().tooltip("更多操作").response();
    ui.key("topbar-more-menu", |ui| {
        ui.dropdown_menu(&more_btn).children(|ui| {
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

/// 渲染无边框窗口右侧自绘控制按钮（最小化 / 最大化还原 / 关闭，对齐 Electron `.window-controls`）。
fn render_window_controls(ui: &mut Ui<'_>, palette: &UiPalette) {
    let fg = palette.text_secondary;
    let hover_bg = palette.surface_2;
    let maximized = ui.window_maximized();
    ui.row().h(44).pl(6).gap(0).items_center().children(|ui| {
        if win_ctrl_btn(ui, hover_bg, fg, "最小化", |p, c| {
            p.line((1.0, 5.5), (10.0, 5.5), 1.1, c);
        }) {
            ui.minimize_window();
        }
        let max_tip = if maximized { "还原窗口" } else { "最大化" };
        if win_ctrl_btn(ui, hover_bg, fg, max_tip, |p, c| {
            p.line((1.5, 1.5), (9.5, 1.5), 1.1, c);
            p.line((9.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 9.5), (1.5, 9.5), 1.1, c);
            p.line((1.5, 9.5), (1.5, 1.5), 1.1, c);
        }) {
            ui.set_window_maximized(!maximized);
        }
        if win_ctrl_btn(ui, palette.danger_soft, fg, "关闭", |p, c| {
            p.line((1.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 1.5), (1.5, 9.5), 1.1, c);
        }) {
            ui.close_window();
        }
    });
}

/// 绘制单个 42×44 矢量窗口控制按钮并返回是否被点击。
fn win_ctrl_btn(
    ui: &mut Ui<'_>,
    hover_bg: Color,
    fg: Color,
    tip: &str,
    draw: impl FnOnce(&mut cpui::Painter<'_>, Color),
) -> bool {
    let (_, resp) = ui
        .row()
        .w(42)
        .h(44)
        .center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            ui.canvas(11, 11).paint(|p| draw(p, fg));
        });
    ui.tooltip(&resp, tip);
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}

/// 渲染 30px Zotero 式顶层标签页（固定文献库主标签 + 可关闭阅读标签页）。
pub(crate) fn render_tab_strip(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .h(30)
        .px(10)
        .gap(4)
        .items_center()
        .bg(palette.tabbar_bg)
        .border(1, border)
        .children(|ui| {
            render_tab_item(ui, None, "文献库", IconName::Files, state.active_tab_id.is_none(), false, palette, actions);
            for tab in &state.reader_tabs {
                let active = state.active_tab_id.as_deref() == Some(tab.id.as_str());
                let short = truncate_label(&tab.title, 22);
                let label = format!("{} · {}", tab.kind, short);
                render_tab_item(ui, Some(tab.id.clone()), &label, IconName::FileText, active, true, palette, actions);
            }
            ui.spacer();
            if !state.reader_tabs.is_empty() {
                ui.text(format_args!("已打开 {} 篇阅读标签", state.reader_tabs.len())).text_sm().muted();
            }
        });
}

/// 渲染单个顶层标签胶囊（支持激活态底色与阅读标签关闭按钮）。
#[allow(clippy::too_many_arguments)]
fn render_tab_item(
    ui: &mut Ui<'_>,
    tab_id: Option<String>,
    label: &str,
    icon: IconName,
    active: bool,
    closable: bool,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let bg = if active { palette.card_bg } else { Color::hex(0).alpha(0.0) };
    let border = if active { ui.theme().border_strong } else { Color::hex(0).alpha(0.0) };
    ui.row()
        .h(24)
        .px(8)
        .gap(4)
        .items_center()
        .rounded(6)
        .bg(bg)
        .border(1, border)
        .children(|ui| {
            let fg = if active { palette.accent_text } else { palette.text_secondary };
            ui.icon(icon).size(12).text_color(fg);
            if ui.button(label).ghost().small().clicked() {
                actions.push(UiAction::SelectTab(tab_id.clone()));
            }
            if closable
                && let Some(id) = tab_id
                && ui.button("关闭标签").icon(IconName::Close).icon_only().ghost().small().tooltip("关闭阅读标签").clicked()
            {
                actions.push(UiAction::CloseReaderTab(id));
            }
        });
}

/// 按字符数截断过长标签标题以保持顶栏紧凑整洁。
fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}
