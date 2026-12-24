//! 设置中心「数据管理」分组 5 张卡片表单渲染（并转发云同步/偏好渲染入口）。

use crate::settings_actions::SettingsAction;
use crate::settings_dialog::{inline_status, setting_text_field, settings_card};
use crate::settings_state::ZoteroPreviewView;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;
#[path = "zotero_report_view.rs"]
mod zotero_report_view;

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

/// 默认单目录，旧版分离目录保留只读来源。
fn render_data_dirs_card(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let view = &mut state.settings;
    let split = view.config_dir != view.library_dir;
    settings_card(ui, palette.t("数据目录", "Data folder"), palette, |ui| {
        if split {
            ui.text(palette.t("旧版数据分放在两处，合并后保留原文件。", "Two legacy folders detected. Originals will be kept.")).text_sm();
            ui.text(format_args!("{}  {}", palette.t("配置", "Settings"), view.config_dir)).text_sm().muted();
            ui.text(format_args!("{}  {}", palette.t("文献库", "Library"), view.library_dir)).text_sm().muted();
        } else {
            ui.text(palette.t("文献库、调研库、附件和设置保存在一起。", "Library, research, attachments and settings share this folder.")).text_sm().muted();
        }
        let hint = if split { palette.t("选择新的空目录", "Select a new empty folder") } else { &view.library_dir };
        path_picker_row(palette, ui, hint, &mut view.data_dir_draft, "data", actions);
        let label = if split { palette.t("合并旧目录", "Merge old folders") } else { palette.t("应用并搬移", "Move data") };
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(label).primary().small().clicked() {
                let action = if view.data_dir_draft.trim().is_empty() { SettingsAction::PickPath("data".into()) }
                    else { SettingsAction::ApplyDataDirs };
                actions.push(UiAction::Settings(action));
            }
            inline_status(ui, &view.data_path_status, palette);
        });
    });
}

/// 数据目录只记录草稿，Zotero 路径沿用即时保存。
fn path_picker_row(palette: &UiPalette, ui: &mut Ui<'_>, hint: &str, draft: &mut String, key: &str, actions: &mut Vec<UiAction>) {
    if key == "zotero" { ui.text(hint).text_sm().muted(); }
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        if ui.text_input(draft).placeholder(hint).w_fill().small().changed() && key == "zotero" {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
        if ui.button(palette.t("选择…", "Browse…")).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::PickPath(key.into())));
        }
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
                .placeholder(palette.t("默认使用数据目录", "Defaults to the data folder"))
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
        ui.checkbox(&mut state.settings.zotero_copy_files, palette.t("复制附件及资源到本机受管目录", "Copy attachments and assets into managed storage"));
        ui.text(palette.t("取消勾选将引用 Zotero 原文件路径。", "Uncheck to reference original Zotero files.")).text_sm().muted();
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button(palette.t("自动检测", "Detect")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::DetectZotero)); }
            if ui.button(palette.t("扫描预览（两步向导）", "Preview")).primary().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ScanZoteroPreview)); }
            if ui.button(palette.t("直接导入", "Import")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ImportZotero)); }
            if ui.button(palette.t("导入 Zotero 云端 PDF", "Import cloud PDFs")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::MigrateZoteroCloud)); }
        });
        render_zotero_preview_card(ui, state, palette, actions);
        inline_status(ui, &state.settings.zotero_status, palette);
        zotero_report_view::render_report(ui, &mut state.settings, palette, actions);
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
        render_zotero_preview_summary(ui, preview, palette);
        render_zotero_preview_options(ui, preview, palette, actions);
    });
}

/// 展示扫描数量、缺失附件和最多四篇示例文献。
fn render_zotero_preview_summary(ui: &mut Ui<'_>, preview: &ZoteroPreviewView, palette: &UiPalette) {
    let ZoteroPreviewView { new_count, dup_count, att_count, folder_count, note_count, missing_count, issue_count, .. } = preview;
    let (summary, warnings) = if palette.language == crate::UiLanguage::EnUs {
        (format!("Preview: {new_count} new · {dup_count} existing or updated · {att_count} attachments · {folder_count} folders · {note_count} notes"),
         format!("{missing_count} missing or undownloaded attachments · {issue_count} read or conversion issues"))
    } else {
        (format!("扫描预览：预计新增 {new_count} 篇 · 已存在/补全 {dup_count} 篇 · 附件 {att_count} 份 · 文件夹 {folder_count} 个 · 笔记 {note_count} 条"),
         format!("缺失 / 未下载附件 {missing_count} 份 · 读取或转换问题 {issue_count} 项"))
    };
    ui.text(summary).text_sm().font_semibold();
    ui.text(warnings).text_sm().muted();
    if !preview.sample_titles.is_empty() {
        ui.text(palette.t("示例文献：", "Sample papers")).text_sm().muted();
        for title in preview.sample_titles.iter().take(4) {
            ui.text(format_args!("• {title}")).text_sm().truncate();
        }
    }
}

/// 渲染导入选项并派发取消或确认导入动作。
fn render_zotero_preview_options(ui: &mut Ui<'_>, preview: &mut ZoteroPreviewView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.flow().w_fill().gap(10).children(|ui| {
        ui.checkbox(&mut preview.import_tags, palette.t("导入标签", "Import tags"));
        ui.checkbox(&mut preview.import_folders, palette.t("导入文件夹", "Import folders"));
        ui.checkbox(&mut preview.import_notes, palette.t("导入笔记", "Import notes"));
    });
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(palette.t("取消预览", "Cancel preview")).ghost().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::CancelZoteroPreview));
        }
        if ui.button(palette.t("确认导入", "Confirm import")).primary().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::ConfirmZoteroImport {
                import_tags: preview.import_tags,
                import_folders: preview.import_folders,
                import_notes: preview.import_notes,
            }));
        }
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
        ui.text(palette.t("自动补建受管附件的文字索引，扫描件可在阅读器里手动识别。", "Managed files are indexed automatically. Run OCR in the reader for scans.")).text_sm().muted();
        ui.text(&state.settings.pdf_index_stats).text_sm().muted();
        render_fulltext_controls(ui, running, palette, actions);
        if running { render_fulltext_progress_bar(ui, state, palette); }
        inline_status(ui, &state.settings.pdf_index_status, palette);
    });
}

/// 按全文索引运行状态显示刷新、取消、构建或清除按钮。
fn render_fulltext_controls(ui: &mut Ui<'_>, running: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        if ui.button(palette.t("更新统计数字", "Refresh")).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::RefreshFulltextStats));
        }
        if running {
            if ui.button(palette.t("取消构建", "Cancel")).danger().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::CancelFulltextIndex));
            }
        } else {
            if ui.button(palette.t("手动构建", "Build manually")).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BuildFulltextIndex));
            }
            if ui.button(palette.t("清除索引", "Clear index")).danger().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ClearFulltextIndex));
            }
        }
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
        ui.text(palette.t("新增文献自动查重并补入调研库，保留已有题录。", "New papers are checked automatically. Existing records are kept.")).text_sm().muted();
        ui.text(&state.settings.research_stats_text).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button(palette.t("刷新统计", "Refresh")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshResearchStats));
            }
            if ui.button(palette.t("补全摘要", "Find abstracts")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BackfillResearchAbstracts));
            }
            if ui.button(palette.t("检查遗漏", "Check for missing papers")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RegisterLibraryResearch));
            }
        });
        inline_status(ui, &state.settings.research_status, palette);
    });
}
