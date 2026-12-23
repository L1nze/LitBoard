//! 中间主工作区辅助视图：批注/笔记/附件命中列表、空状态新手引导卡、底栏与键盘导航。

use crate::research_view::t;
use crate::settings_actions::SettingsAction;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{CitationStyle, FolderItemView, ResultViewMode};
use crate::theme::UiPalette;
use cpui::{IconName, Key, Ui};

/// 渲染批注/笔记/附件实体检索命中列表。
pub(crate) fn render_entity_hits_body(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.scroll().fill().p(10).gap(8).children(|ui| {
        if state.entity_hits.is_empty() {
            ui.text("当前筛选条件下暂无对应条目。").muted();
            return;
        }
        for hit in &state.entity_hits {
            ui.column()
                .w_fill()
                .p(10)
                .gap(4)
                .rounded(8)
                .bg(palette.page_bg)
                .border(1, border)
                .children(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.row().px(6).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
                            ui.text(&hit.badge).text_sm().text_color(palette.accent_text);
                        });
                        ui.text(&hit.title).font_semibold().truncate();
                        ui.spacer();
                        if state.result_view == ResultViewMode::Attachments
                            && let Some(att_id) = &hit.attachment_id
                        {
                            if ui.button("打开附件").link().small().clicked() {
                                actions.push(UiAction::OpenAttachment {
                                    paper_id: hit.paper_id.clone(),
                                    attachment_id: att_id.clone(),
                                });
                            }
                            if ui.button("定位文件夹").link().small().clicked() {
                                actions.push(UiAction::RevealAttachmentInFolder {
                                    paper_id: hit.paper_id.clone(),
                                    attachment_id: Some(att_id.clone()),
                                });
                            }
                        }
                        if ui.button("定位文献").link().small().clicked() {
                            actions.push(UiAction::SetResultView(ResultViewMode::Papers));
                            actions.push(UiAction::SelectPaper(Some(hit.paper_id.clone())));
                        }
                    });
                    ui.text(&hit.paper_title).text_sm().muted();
                    ui.text(&hit.snippet).text_sm();
                });
        }
    });
}

/// 渲染空状态新手引导卡片（支持载入示例数据与导入文献）。
pub(crate) fn render_empty_state(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().fill().center().p(24).gap(12).children(|ui| {
        ui.icon(IconName::Files).size(28).text_color(palette.accent_text);
        if state.has_active_filters() {
            ui.heading(t(state.language, "未找到匹配的文献", "No matching papers"));
            ui.text("可调整关键词、取消年份/标签筛选或切换检索范围。").muted();
            if ui.button(t(state.language, "清除全部筛选", "Clear filters")).primary().small().clicked() {
                actions.push(UiAction::ClearAllFilters);
            }
            return;
        }
        ui.heading("开始使用 LitBoard 学术工作台");
        ui.text("本地优先文献看板：支持 BibTeX / RIS / CSL-JSON / PDF / EPUB 全离线管理。").muted();
        onboarding(ui, palette, border);
        ui.row().gap(8).children(|ui| {
            if ui.button(t(state.language, "载入示例数据", "Load sample library")).icon(IconName::Sparkle).primary().small().clicked() {
                actions.push(UiAction::LoadDemoData);
            }
            if ui.button("导入文献文件").icon(IconName::FolderOpen).outline().small().clicked() {
                actions.push(UiAction::RequestImportDialog);
            }
        });
    });
}

/// 渲染文献矩阵底部状态栏（含后台索引进度与右侧「列设置」按钮）。
pub(crate) fn render_table_footer(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let active_year = state.selected_year.map(|y| format!(" · 年份 {y}")).unwrap_or_default();
    let active_tag = state.selected_tag.as_ref().map(|t| format!(" · 标签 #{t}")).unwrap_or_default();
    ui.row().w_fill().px(12).py(5).gap(8).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.text(format_args!(
            "{} {} / {}{}{}", t(state.language, "显示", "Showing"),
            state.visible_papers.len(), state.stats.total_active, active_year, active_tag
        )).text_sm().muted().tabular_nums(true);
        render_footer_index_pill(ui, state, palette, actions);
        ui.spacer();
        ui.text(t(state.language, "↑↓ 切换 · Enter 抽屉 · 双击阅读", "↑↓ Move · Enter Details · Double-click Read")).text_sm().muted();
        if ui.button(t(state.language, "列设置", "Columns")).icon(IconName::Table).ghost().small().tooltip("勾选显示扩展列（标签 / 添加时间 / 修改时间 / DOI）").clicked() {
            state.gov.columns_open = true;
        }
    });
}

/// 在主底栏展示后台全文索引实时进度与取消按钮。
fn render_footer_index_pill(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if !state.settings.pdf_index_running { return; }
    let (done, total) = (state.settings.pdf_index_done, state.settings.pdf_index_total);
    ui.row().px(8).py(2).gap(6).rounded(999).items_center().bg(palette.accent_soft).children(|ui| {
        ui.icon(IconName::FileSearch).size(12).text_color(palette.accent_text);
        ui.text(format_args!("{} {done}/{total}", t(state.language, "索引中", "Indexing")))
            .text_sm().font_semibold().text_color(palette.accent_text).tabular_nums(true);
        if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::CancelFulltextIndex));
        }
    });
}

/// 处理文献表上下键导航与回车打开快速详情抽屉（弹窗/抽屉或输入框聚焦时自动屏蔽）。
pub(crate) fn handle_table_keyboard(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let blocked = state.visible_papers.is_empty()
        || state.search_focused
        || state.reader_workbench.inline_text_focused
        || state.detail_editing
        || state.detail_drawer_open
        || state.settings_open
        || state.add_dialog_open
        || state.cite_dialog_open
        || state.export_dialog_open
        || state.paste_dialog_open
        || state.search_help_open
        || state.bridge_dialog_open
        || state.close_confirm_open
        || ui.is_dialog_open("confirm-delete");
    if blocked {
        return;
    }
    let last = state.visible_papers.len() - 1;
    let next = if !ui.input().shift && ui.key_pressed(Key::Down) {
        Some(state.selected_row.map_or(0, |r| (r + 1).min(last)))
    } else if !ui.input().shift && ui.key_pressed(Key::Up) {
        Some(state.selected_row.map_or(0, |r| r.saturating_sub(1)))
    } else {
        None
    };
    if let Some(row) = next && state.selected_row != Some(row) {
        state.selected_row = Some(row);
        actions.push(UiAction::SelectPaper(Some(state.visible_papers[row].id.clone())));
    }
    if ui.key_pressed(Key::Enter) && state.selected_row.is_some() {
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
}

/// 为表格单行绑定 Winc 风格右键上下文菜单（阅读、附件、归入文件夹、状态、引文与删除/恢复）。
pub(crate) fn render_row_context_menu(
    ui: &mut Ui<'_>, row_resp: &cpui::Response, paper: &PaperRowView,
    folders: &[FolderItemView], in_trash: bool, actions: &mut Vec<UiAction>,
) {
    ui.context_menu(row_resp).children(|ui| {
        render_row_open_and_attach_items(ui, paper, in_trash, actions);
        if !in_trash {
            ui.submenu("归入文件夹").icon(IconName::Folder).children(|ui| {
                render_folder_submenu_items(ui, paper, folders, "", 0, actions);
            });
        }
        let (next_st, st_lbl) = if paper.status == "reading" { ("unread", "标记为未读") } else { ("reading", "标记为在读") };
        if ui.menu_item(st_lbl).icon(IconName::Check).clicked() { actions.push(UiAction::SetPaperStatus(paper.id.clone(), next_st.into())); }
        ui.menu_separator();
        if ui.menu_item("复制国标引文 (GB/T 7714)").icon(IconName::Quote).clicked() { actions.push(UiAction::CopyFormattedCitation(paper.id.clone(), CitationStyle::Gbt7714)); }
        if ui.menu_item("复制引用键").icon(IconName::Copy).clicked() { actions.push(UiAction::CopyCitation(paper.citekey.clone())); }
        ui.menu_separator();
        render_row_trash_items(ui, paper, in_trash, actions);
    });
}

/// 递归渲染「归入文件夹」层级子菜单项（含层级缩进与原生右侧 `✓` 勾选指示）。
fn render_folder_submenu_items(
    ui: &mut Ui<'_>, paper: &PaperRowView, folders: &[FolderItemView],
    parent_id: &str, depth: usize, actions: &mut Vec<UiAction>,
) {
    if depth == 0 && folders.is_empty() { ui.menu_item("暂无文件夹").disabled(true); return; }
    if depth > 8 { return; }
    for folder in folders.iter().filter(|f| f.parent_id == parent_id) {
        let indent = "  ".repeat(depth);
        let in_folder = paper.folder_ids.iter().any(|id| id == &folder.id);
        let label = format!("{indent}{}", folder.name);
        if ui.menu_item(label).icon(IconName::Folder).checked(in_folder).clicked() {
            actions.push(UiAction::TogglePaperFolder(paper.id.clone(), folder.id.clone()));
        }
        render_folder_submenu_items(ui, paper, folders, &folder.id, depth + 1, actions);
    }
}

/// 渲染文献行右键菜单的打开阅读、附件管理与单篇全文索引菜单项。
fn render_row_open_and_attach_items(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    in_trash: bool,
    actions: &mut Vec<UiAction>,
) {
    if ui.menu_item("打开阅读标签").icon(IconName::FileOpen).clicked() {
        actions.push(UiAction::OpenPaperReader(paper.id.clone()));
    }
    if ui.menu_item("快速详情抽屉").icon(IconName::PanelRight).clicked() {
        actions.push(UiAction::SelectPaper(Some(paper.id.clone())));
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
    if !in_trash {
        if ui.menu_item("外部程序打开").icon(IconName::ExternalLink).clicked() {
            actions.push(UiAction::OpenAttachmentExternal {
                paper_id: paper.id.clone(),
                attachment_id: None,
            });
        }
        if ui.menu_item("打开所在位置").icon(IconName::FolderOpen).clicked() {
            actions.push(UiAction::RevealAttachmentInFolder {
                paper_id: paper.id.clone(),
                attachment_id: None,
            });
        }
        if ui.menu_item("添加附件…").icon(IconName::Paperclip).clicked() {
            actions.push(UiAction::RequestAttachFilesToPaper(paper.id.clone()));
        }
        if ui.menu_item("构建全文索引").icon(IconName::FileSearch).clicked() {
            actions.push(UiAction::BuildPaperFulltext(paper.id.clone()));
        }
    }
    ui.menu_separator();
}

/// 渲染文献行右键菜单的回收站恢复或移入回收站菜单项。
fn render_row_trash_items(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    in_trash: bool,
    actions: &mut Vec<UiAction>,
) {
    if in_trash {
        if ui.menu_item("恢复文献").icon(IconName::Undo).clicked() {
            actions.push(UiAction::RestorePaper(paper.id.clone()));
        }
        if ui.menu_item("彻底删除").icon(IconName::Trash).danger().clicked() {
            actions.push(UiAction::PurgePaper(paper.id.clone()));
        }
    } else if ui.menu_item("移入回收站").icon(IconName::Trash).danger().clicked() {
        actions.push(UiAction::ConfirmDeletePaper(paper.id.clone()));
    }
}

/// 显示入门操作。
fn onboarding(ui: &mut Ui<'_>, palette: &UiPalette, border: cpui::Color) {
    ui.row().gap(10).children(|ui| {
        for (num, title, desc) in [
            ("1", "导入文献", "支持 BibTeX / RIS / PDF"),
            ("2", "阅读批注", "双击打开内置阅读标签"),
            ("3", "引用写作", "一键生成国标 / APA 引文"),
        ] {
            ui.column().w(165).p(10).gap(4).rounded(9).bg(palette.page_bg).border(1, border).children(|ui| {
                ui.text(format_args!("{num}. {title}")).font_semibold();
                ui.text(desc).text_sm().muted();
            });
        }
    });
}
