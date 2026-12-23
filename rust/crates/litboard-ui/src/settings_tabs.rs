//! 设置中心「数据管理」分组 5 张卡片表单渲染（并转发云同步/偏好渲染入口）。

use crate::settings_actions::SettingsAction;
use crate::settings_dialog::{inline_status, setting_text_field, settings_card};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;

pub(crate) use crate::settings_cloud_prefs_tab::{render_cloud_tab, render_prefs_tab};

/// 渲染「数据管理」分组全部 5 张卡片。
pub(crate) fn render_storage_tab(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_data_dirs_card(ui, state, palette, actions);
    render_agent_session_card(ui, state, palette, actions);
    render_zotero_card(ui, state, palette, actions);
    render_fulltext_card(ui, state, palette, actions);
    render_research_card(ui, state, palette, actions);
}

/// 渲染本地数据位置（配置目录与文献库目录）卡片。
fn render_data_dirs_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("本地数据位置", "Local data"), palette, |ui| {
        path_picker_row(palette, ui, palette.t("配置与缓存目录", "Settings and cache"), &mut state.settings.config_dir, "config", actions);
        path_picker_row(palette, ui, palette.t("文献库目录", "Library"), &mut state.settings.library_dir, "library", actions);
        ui.text(palette.t("配置目录放设置、同步附件与批注图片；文献库目录放数据库、全文索引和备份。目标须为空目录或当前目录。", "Settings include synced files and annotation images. The library holds the database, search index and backups. Choose an empty folder or the current one."))
            .text_sm()
            .muted();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("应用并搬移", "Move data")).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ApplyDataDirs));
            }
            inline_status(ui, &state.settings.data_path_status, palette);
        });
    });
}

/// 渲染带「选择…」按钮的目录输入框行。
fn path_picker_row(
    palette: &UiPalette,
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    key: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(3).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.text_input(value).placeholder(palette.t("选择或输入目录路径", "Choose or enter a path")).w_fill().small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            if ui.button(palette.t("选择…", "Browse…")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PickPath(key.to_owned())));
            }
        });
    });
}

/// 渲染 AI 助手会话记录目录卡片。
fn render_agent_session_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("会话记录（AI 助手）", "AI chat history"), palette, |ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.text_input(&mut state.settings.agent_session_root)
                .placeholder(palette.t("默认：文档\\LitBoard", "Default folder in Documents"))
                .w_fill()
                .small()
                .changed()
            {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            if ui.button(palette.t("选择", "Browse")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PickPath("agent".into())));
            }
            if ui.button(palette.t("打开", "Open")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::OpenFolder("agent".into())));
            }
        });
        ui.text(palette.t("会话目录保存对话、工具结果与生成文件，不随缓存清理。", "Clearing the cache keeps chats, tool results and generated files.")).text_sm().muted();
    });
}

/// 显示只读导入与云端附件迁移。
fn render_zotero_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("Zotero 文献库（可选，只读）", "Zotero library (optional, read-only)"), palette, |ui| {
        setting_text_field(ui, palette.t("Zotero 云附件子目录", "Zotero cloud folder"), &mut state.settings.zotero_webdav_folder, "zotero", actions);
        path_picker_row(palette, ui, palette.t("本机数据目录", "Local folder"), &mut state.settings.zotero_dir, "zotero", actions);
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button(palette.t("自动检测", "Detect")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::DetectZotero)); }
            if ui.button(palette.t("扫描预览（两步向导）", "Preview")).primary().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ScanZoteroPreview)); }
            if ui.button(palette.t("直接导入", "Import")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ImportZotero)); }
            if ui.button(palette.t("导入 Zotero 云端 PDF", "Import cloud PDFs")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::MigrateZoteroCloud)); }
        });
        render_zotero_preview_card(ui, state, palette, actions);
        inline_status(ui, &state.settings.zotero_status, palette);
    });
}

/// 显示导入预览。
fn render_zotero_preview_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(preview) = state.settings.zotero_preview.as_mut() else { return };
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(6).rounded(7).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.text(format_args!(
            "扫描预览：预计新增 {} 篇 · 已存在/补全 {} 篇 · 附件 {} 份 · 文件夹 {} 个 · 笔记 {} 条",
            preview.new_count, preview.dup_count, preview.att_count, preview.folder_count, preview.note_count
        )).text_sm().font_semibold();
        if !preview.sample_titles.is_empty() {
            ui.text("示例文献：").text_sm().muted();
            for title in preview.sample_titles.iter().take(4) {
                ui.text(format_args!("• {title}")).text_sm().truncate();
            }
        }
        ui.flow().w_fill().gap(10).children(|ui| {
            ui.checkbox(&mut preview.import_tags, "导入标签");
            ui.checkbox(&mut preview.import_folders, "导入文件夹");
            ui.checkbox(&mut preview.import_notes, "导入笔记");
        });
        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            if ui.button("取消预览").ghost().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::CancelZoteroPreview));
            }
            if ui.button("确认导入").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ConfirmZoteroImport {
                    import_tags: preview.import_tags,
                    import_folders: preview.import_folders,
                    import_notes: preview.import_notes,
                }));
            }
        });
    });
}

/// 渲染 PDF/EPUB 全文索引管理卡片（支持后台进度条与取消）。
fn render_fulltext_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let running = state.settings.pdf_index_running;
    settings_card(ui, palette.t("全文索引（PDF / EPUB）", "Full-text index (PDF / EPUB)"), palette, |ui| {
        ui.text(&state.settings.pdf_index_stats).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button(palette.t("更新统计数字", "Refresh")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshFulltextStats));
            }
            if running {
                if ui.button(palette.t("取消构建", "Cancel")).danger().small().clicked() {
                    actions.push(UiAction::Settings(SettingsAction::CancelFulltextIndex));
                }
            } else {
                if ui.button(palette.t("构建索引", "Build index")).primary().small().clicked() {
                    actions.push(UiAction::Settings(SettingsAction::BuildFulltextIndex));
                }
                if ui.button(palette.t("清除索引", "Clear index")).danger().small().clicked() {
                    actions.push(UiAction::Settings(SettingsAction::ClearFulltextIndex));
                }
            }
        });
        if running { render_fulltext_progress_bar(ui, state, palette); }
        inline_status(ui, &state.settings.pdf_index_status, palette);
    });
}

/// 渲染后台全文索引的百分比进度条。
fn render_fulltext_progress_bar(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let (done, total) = (state.settings.pdf_index_done, state.settings.pdf_index_total);
    let ratio = if total == 0 { 0.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) };
    let pct = (ratio * 100.0).round() as u32;
    let fill_w = (ui.available_width().max(120.0) * ratio).max(if done > 0 { 4.0 } else { 0.0 });
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.row().w_fill().h(6).rounded(999).bg(palette.surface_2).overflow_hidden().children(|ui| {
            ui.row().w(fill_w).h(6).rounded(999).bg(palette.bar_fill).children(|_| {});
        });
        ui.text(format_args!("{pct}%")).text_sm().text_color(palette.accent_text).tabular_nums(true);
    });
}

/// 渲染调研库统计、摘要补全与关联卡片。
fn render_research_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("调研库（AI 助手）", "Research database"), palette, |ui| {
        ui.text(&state.settings.research_stats_text).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button(palette.t("刷新统计", "Refresh")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshResearchStats));
            }
            if ui.button(palette.t("补全摘要", "Find abstracts")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BackfillResearchAbstracts));
            }
            if ui.button(palette.t("文献库关联调研库", "Link library")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RegisterLibraryResearch));
            }
        });
        inline_status(ui, &state.settings.research_status, palette);
    });
}
