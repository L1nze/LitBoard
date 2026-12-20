//! 顶部紧凑工具栏（44px）与 Zotero 式顶层标签页（30px）。
//! 包含品牌徽标、核心操作组、撤销重做、主题预设切换、更多菜单与阅读标签条。

use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Rect, Ui};

/// 渲染 44px 紧凑顶栏（品牌区、核心操作、撤销/重做、导出、主题与更多菜单）。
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
        .px(12)
        .gap(8)
        .items_center()
        .bg(palette.topbar_bg)
        .border(1, border)
        .children(|ui| {
            render_brand_group(ui, state, palette, actions);
            ui.vertical_separator();
            render_primary_actions(ui, state, actions);
            ui.spacer();
            render_right_controls(ui, state, palette, actions);
        });
}

/// 渲染品牌几何徽标、版本胶囊与检查更新按钮。
fn render_brand_group(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let accent = ui.theme().accent;
    ui.canvas(22, 22).paint(|p| {
        p.rounded(Rect::new(0.0, 0.0, 22.0, 22.0), 6.0, accent);
        let white = Color::hex(0xffffff);
        p.rounded(Rect::new(4.5, 4.5, 5.5, 13.0), 1.5, white.alpha(0.95));
        p.rounded(Rect::new(12.0, 4.5, 5.5, 8.0), 1.5, white.alpha(0.72));
        p.rounded(Rect::new(12.0, 14.0, 5.5, 3.5), 1.2, white.alpha(0.95));
    });
    ui.text("LitBoard").font_bold().text_size(14);
    ui.row()
        .px(6)
        .py(1)
        .rounded(999)
        .bg(palette.accent_soft)
        .children(|ui| {
            ui.text("v0.2").text_sm().text_color(palette.accent_text).font_semibold();
        });
    if ui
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

/// 渲染顶栏左侧核心学术操作组。
fn render_primary_actions(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("导入").icon(IconName::FolderOpen).outline().small().tooltip("导入 .bib / .ris / .pdf / .json").clicked() {
        actions.push(UiAction::RequestImportDialog);
    }
    if ui.button("添加").icon(IconName::Plus).primary().small().tooltip("按 DOI / arXiv / 标题添加或手动录入").clicked() {
        state.add_dialog_open = true;
    }
    if ui.button("补全").icon(IconName::Sparkle).ghost().small().tooltip("一键补全缺失元数据").clicked() {
        actions.push(UiAction::QuickEnrichMetadata);
    }
    if ui.button("引文").icon(IconName::Quote).ghost().small().tooltip("生成并复制 APA / 国标 / MLA / BibTeX 引文").clicked() {
        state.cite_dialog_open = true;
    }
    if ui.button("扩展").icon(IconName::Package).ghost().small().tooltip("浏览器扩展接收桥状态").clicked() {
        state.bridge_dialog_open = true;
    }
}

/// 渲染顶栏右侧撤销/重做、导出、同步、主题预设、设置与更多菜单。
fn render_right_controls(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("撤销").icon(IconName::Undo).icon_only().ghost().small().disabled(!state.can_undo).tooltip("撤销").clicked() {
        actions.push(UiAction::Undo);
    }
    if ui.button("重做").icon(IconName::Redo).icon_only().ghost().small().disabled(!state.can_redo).tooltip("重做").clicked() {
        actions.push(UiAction::Redo);
    }
    if ui.button("导出").icon(IconName::Upload).outline().small().clicked() {
        state.export_dialog_open = true;
        actions.push(UiAction::SelectExportFormat(state.export_format));
    }
    ui.vertical_separator();
    if ui.button("同步").icon(IconName::Sync).icon_only().ghost().small().tooltip(&state.sync_status).clicked() {
        actions.push(UiAction::TriggerSyncCheck);
    }
    let theme_icon = if state.theme_preset.is_dark() { IconName::Moon } else { IconName::Sun };
    if ui
        .button(state.theme_preset.label())
        .icon(theme_icon)
        .outline()
        .small()
        .tooltip("一键切换视觉风格预设")
        .clicked()
    {
        actions.push(UiAction::CycleThemePreset);
    }
    if ui.button("设置").icon(IconName::Settings).icon_only().ghost().small().tooltip("应用与主题设置").clicked() {
        actions.push(UiAction::OpenSettings);
    }
    let more_btn = ui.button("更多").icon(IconName::More).icon_only().ghost().small().tooltip("更多导入操作").response();
    ui.key("topbar-more-menu", |ui| {
        ui.dropdown_menu(&more_btn).children(|ui| {
            if ui.menu_item("粘贴 BibTeX…").icon(IconName::FileText).clicked() {
                state.paste_dialog_open = true;
            }
            if ui.menu_item("导入文件夹…").icon(IconName::FolderPlus).clicked() {
                actions.push(UiAction::RequestImportFolderDialog);
            }
            ui.menu_separator();
            if ui.menu_item("载入示例文献库").icon(IconName::Sparkle).clicked() {
                actions.push(UiAction::LoadDemoData);
            }
        });
    });
    let _ = palette;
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
            let clicked = ui.button(label).ghost().small().clicked();
            if clicked {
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
