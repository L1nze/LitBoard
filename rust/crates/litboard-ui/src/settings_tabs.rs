//! 设置中心「数据与备份」分组 6 张卡片表单渲染（并转发云同步/偏好渲染入口）。

use crate::settings_actions::SettingsAction;
use crate::settings_dialog::{inline_status, setting_text_field, settings_card};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;

pub(crate) use crate::settings_cloud_prefs_tab::{render_cloud_tab, render_prefs_tab};

/// 渲染「数据与备份」分组全部 6 张卡片。
pub(crate) fn render_storage_tab(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_data_dirs_card(ui, state, palette, actions);
    render_agent_session_card(ui, state, palette, actions);
    render_zotero_card(ui, state, palette, actions);
    render_backup_card(ui, state, palette, actions);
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
    settings_card(ui, "本地数据位置", palette, |ui| {
        path_picker_row(ui, "配置与缓存目录", &mut state.settings.config_dir, "config", actions);
        path_picker_row(ui, "文献库目录", &mut state.settings.library_dir, "library", actions);
        ui.text("配置目录放设置、同步附件与批注图片；文献库目录放数据库、全文索引和备份。目标须为空目录或当前目录。")
            .text_sm()
            .muted();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("应用并搬移").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ApplyDataDirs));
            }
            inline_status(ui, &state.settings.data_path_status, palette);
        });
    });
}

/// 渲染带「选择…」按钮的目录输入框行。
fn path_picker_row(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    key: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(3).children(|ui| {
        ui.text(label).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.text_input(value).placeholder("选择或输入目录路径").w_fill().small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            if ui.button("选择…").outline().small().clicked() {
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
    settings_card(ui, "会话记录（AI 助手）", palette, |ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.text_input(&mut state.settings.agent_session_root)
                .placeholder("默认：文档\\LitBoard")
                .w_fill()
                .small()
                .changed()
            {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            if ui.button("选择").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PickPath("agent".into())));
            }
            if ui.button("打开").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::OpenFolder("agent".into())));
            }
        });
        ui.text("会话目录保存对话、工具结果与生成文件，不随缓存清理。").text_sm().muted();
    });
}

/// 渲染 Zotero 只读导入（支持两步扫描预览向导 + 兼容一键导入）与云端 PDF 迁移卡片。
fn render_zotero_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "Zotero 文献库（可选，只读）", palette, |ui| {
        setting_text_field(ui, "Zotero 云附件子目录", &mut state.settings.zotero_webdav_folder, "zotero", actions);
        path_picker_row(ui, "本机数据目录", &mut state.settings.zotero_dir, "zotero", actions);
        ui.flow().w_fill().gap(6).children(|ui| {
            if ui.button("自动检测").outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::DetectZotero)); }
            if ui.button("扫描预览（两步向导）").primary().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ScanZoteroPreview)); }
            if ui.button("直接导入").outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ImportZotero)); }
            if ui.button("导入 Zotero 云端 PDF").outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::MigrateZoteroCloud)); }
        });
        render_zotero_preview_card(ui, state, palette, actions);
        inline_status(ui, &state.settings.zotero_status, palette);
    });
}

/// 渲染 Zotero 两步向导第 2 步预览卡片（统计摘要、示例标题与导入开关）。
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

/// 渲染完整备份与快照恢复卡片（路径操作与保留策略分两行整齐排布）。
fn render_backup_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "完整备份（自动轮换，含全部附件）", palette, |ui| {
        ui.column().w_fill().gap(3).children(|ui| {
            ui.text("备份目录（须独立于配置与文献库目录）").text_sm().muted();
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui.text_input(&mut state.settings.backup_dir).placeholder("选择或输入独立备份目录").w_fill().small().changed() {
                    actions.push(UiAction::Settings(SettingsAction::SaveNow));
                }
                if ui.button("选择…").outline().small().clicked() {
                    actions.push(UiAction::Settings(SettingsAction::PickPath("backup".into())));
                }
                if ui.button("打开目录").outline().small().disabled(state.settings.backup_dir.trim().is_empty()).clicked() {
                    actions.push(UiAction::Settings(SettingsAction::OpenFolder("backup".into())));
                }
            });
        });
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("保留份数").text_sm().muted();
            if ui.text_input(&mut state.settings.backup_keep_limit).placeholder("7").w(60).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            ui.text("份").text_sm().muted();
            ui.spacer();
            if ui.button("刷新快照").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshBackups));
            }
            if ui.button("立即完整备份").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::CreateBackup));
            }
        });
        ui.text("包含数据库、附件与批注截图；绝不包含 WebDAV / API 凭据及扩展令牌。").text_sm().muted();
        render_backup_list(ui, state, palette, actions);
        inline_status(ui, &state.settings.backup_status, palette);
    });
}

/// 渲染已有备份快照列表及一键恢复按钮。
fn render_backup_list(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    for item in state.settings.backups.iter().take(5) {
        ui.row().w_fill().px(8).py(5).gap(8).items_center().rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(&item.snapshot_id).text_sm().mono();
            ui.text(format_args!("{} · 附件 {}", item.created_at, item.asset_count)).text_sm().muted();
            ui.spacer();
            if ui.button("恢复").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RestoreBackup(item.snapshot_id.clone())));
            }
        });
    }
}

/// 渲染 PDF/EPUB 全文索引管理卡片。
fn render_fulltext_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "全文索引（PDF / EPUB）", palette, |ui| {
        ui.text(&state.settings.pdf_index_stats).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button("更新统计数字").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshFulltextStats));
            }
            if ui.button("构建索引").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BuildFulltextIndex));
            }
            if ui.button("清除索引").danger().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ClearFulltextIndex));
            }
        });
        inline_status(ui, &state.settings.pdf_index_status, palette);
    });
}

/// 渲染调研库统计、摘要补全与关联卡片。
fn render_research_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "调研库（AI 助手）", palette, |ui| {
        ui.text(&state.settings.research_stats_text).text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button("刷新统计").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RefreshResearchStats));
            }
            if ui.button("补全摘要").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BackfillResearchAbstracts));
            }
            if ui.button("文献库关联调研库").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RegisterLibraryResearch));
            }
        });
        inline_status(ui, &state.settings.research_status, palette);
    });
}
