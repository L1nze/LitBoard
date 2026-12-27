//! 模态抽屉、设置弹窗、删除确认、重载与退出保护弹窗渲染。
//! 所有浮层均经 `ui.key(...)` 隔离独立 ID 作用域，根除 CPUI 0.4.1 Overlay 序号漂移缺陷。

use crate::dialogs_extra::render_tool_dialogs;
use crate::settings_dialog::render_settings_dialog;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::sync_dialogs::render_sync_dialogs;
use crate::theme::UiPalette;
use cpui::{IconName, Ui, t};

/// JSON 整库恢复确认需要展示的备份与文献数量。
#[derive(Debug, Clone)]
pub struct JsonRestorePrompt {
    /// 用户选择的备份路径。
    pub path: String,
    /// 备份中的文献数量。
    pub incoming: usize,
    /// 当前文献库的文献数量。
    pub current: usize,
}

/// 渲染快速详情抽屉（独立 `ui.key` 作用域，避免淡出帧干扰其它弹窗 Overlay ID）。
pub(crate) fn render_detail_drawer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-detail-drawer", |ui| {
        sync_dialog_flag(ui, "detail", state.detail_drawer_open);
        let paper = state.focused_paper().cloned();
        ui.drawer("detail").title(t!("detail-title")).w(440).children(|ui| match paper {
            None => {
                ui.text(t!("detail-empty")).muted();
            }
            Some(p) => render_drawer_paper_card(ui, &p, palette, actions),
        });
        if ui.dialog_dismissed("detail") {
            state.detail_drawer_open = false;
            actions.push(UiAction::ToggleDetailDrawer(false));
        }
    });
}

/// 渲染快速详情抽屉内的文献概览卡片与快捷操作按钮。
fn render_drawer_paper_card(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().gap(10).children(|ui| {
        ui.heading(&paper.title);
        ui.text(format_args!("{}: {}", t!("detail-authors"), paper.authors)).muted();
        ui.text(format_args!("{}: {}", t!("detail-venue"), paper.venue)).muted();
        if !paper.doi.is_empty() {
            ui.text(format_args!("{}: {}", t!("detail-doi"), paper.doi)).mono();
        }
        if !paper.tags.is_empty() {
            ui.text(format_args!("{}: {}", t!("detail-tags"), paper.tags.join(" · "))).muted();
        }
        ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
            let abs = if paper.abstract_text.trim().is_empty() { palette.t("暂无摘要", "No abstract") } else { &paper.abstract_text };
            ui.text(abs).text_sm();
        });
        render_drawer_paper_actions(ui, paper, palette, actions);
    });
}

/// 渲染文献详情抽屉中的操作。
fn render_drawer_paper_actions(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().gap(8).children(|ui| {
        if ui.button(palette.t("打开阅读", "Open in reader")).icon(IconName::FileOpen).primary().small().clicked() {
            ui.close_dialog("detail");
            actions.push(UiAction::ToggleDetailDrawer(false));
            actions.push(UiAction::OpenPaperReader(paper.id.clone()));
        }
        if ui.button(t!("btn-copy-cite")).icon(IconName::Copy).outline().small().clicked() {
            actions.push(UiAction::CopyCitation(paper.citekey.clone()));
        }
        if ui.button(t!("btn-delete")).icon(IconName::Trash).small().danger().clicked() {
            ui.open_dialog("confirm-delete");
        }
    });
}

/// 渲染全部弹窗（均按独立 `ui.key` 作用域隔离，确保 Escape 与遮罩点击稳定命中）。
pub(crate) fn render_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_settings_dialog(ui, state, palette, actions);
    render_sync_dialogs(ui, state, palette, actions);
    render_tool_dialogs(ui, state, palette, actions);
    render_delete_alert(ui, state, palette, actions);
    render_json_restore_alert(ui, state, palette, actions);
    render_reload_alert(ui, state, palette, actions);
    render_close_alert(ui, state, palette, actions);
}

/// 渲染删除文献二次确认弹窗（独立 `ui.key` 作用域）。
fn render_delete_alert(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-delete-alert", |ui| {
        let target = state.focused_paper().cloned();
        let title = target.as_ref().map(|p| p.title.as_str()).unwrap_or("");
        let confirmed = ui
            .alert_dialog("confirm-delete", t!("dialog-delete-title"))
            .description(t!("dialog-delete-body", title = title))
            .confirm(t!("btn-delete"))
            .cancel(palette.t("取消", "Cancel"))
            .danger()
            .confirmed();
        if confirmed && let Some(paper) = target {
            actions.push(UiAction::ConfirmDeletePaper(paper.id));
        }
    });
}

/// 单独确认 JSON 整库恢复，取消或关闭均放弃待确认计划。
fn render_json_restore_alert(
    ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-json-restore", |ui| {
        sync_dialog_flag(ui, "confirm-json-restore", state.restore_json_prompt.is_some());
        let confirmed = ui.alert_dialog("confirm-json-restore", palette.t("恢复 JSON 备份", "Restore JSON backup"))
            .description(state.restore_json_prompt.as_ref().map(|prompt| restore_description(prompt, palette)).unwrap_or_default())
            .cancel(palette.t("取消", "Cancel"))
            .confirm(palette.t("替换并恢复", "Replace and restore"))
            .danger()
            .confirmed();
        if state.restore_json_prompt.is_some() {
            if confirmed {
                actions.push(UiAction::ConfirmJsonRestore);
            } else if ui.dialog_dismissed("confirm-json-restore") {
                actions.push(UiAction::CancelJsonRestore);
            }
        }
    });
}

/// 按当前语种生成恢复影响和自动备份说明。
fn restore_description(prompt: &JsonRestorePrompt, palette: &UiPalette) -> String {
    let JsonRestorePrompt { path, incoming, current } = prompt;
    if palette.language == crate::UiLanguage::EnUs {
        format!("Restoring {incoming} papers from {path} will replace the current library’s {current} papers, folders, notes, and other data. LitBoard will back up the current library first.")
    } else {
        format!("恢复 {path} 中的 {incoming} 篇文献将替换当前库的 {current} 篇文献及目录、笔记等数据。确认后将先备份当前本地库，再执行恢复。")
    }
}

/// 提示具体退出影响并默认返回。
fn render_close_alert(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-close-alert", |ui| {
        sync_dialog_flag(ui, "confirm-close", state.close_confirm_open);
        let copy = close_copy(state, palette);
        let (cancelled, confirmed) = render_discard_contents(ui, "confirm-close", copy).unwrap_or_default();
        if confirmed {
            state.close_confirm_open = false;
            actions.push(UiAction::ConfirmQuit);
        } else if cancelled || ui.dialog_dismissed("confirm-close") {
            state.close_confirm_open = false;
            actions.push(UiAction::CancelQuit);
        }
    });
}

/// 提醒重载会放弃草稿，默认返回编辑。
fn render_reload_alert(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-reload-alert", |ui| {
        let key = "confirm-reload-library";
        sync_dialog_flag(ui, key, state.reload_confirm_open);
        if !state.reload_confirm_open { return; }
        let copy = (
            palette.t("重新加载数据库", "Reload Library"),
            palette.t("重新加载会放弃未保存的修改。你可以返回复制草稿，再重新加载。",
                "Reloading discards unsaved changes. You can go back and copy your drafts before reloading."),
            palette.t("放弃修改并重新加载", "Discard changes and reload"),
            palette.t("返回并保留草稿", "Go back and keep drafts"),
        );
        let (cancelled, confirmed) = render_discard_contents(ui, key, copy).unwrap_or_default();
        if confirmed {
            actions.push(UiAction::ConfirmReloadLibrary);
        } else if cancelled || ui.dialog_dismissed(key) {
            actions.push(UiAction::CancelReloadLibrary);
        }
    });
}

/// 让长错误可滚动，并保持返回按钮优先。
fn render_discard_contents(ui: &mut Ui<'_>, key: &str, (title, description, confirm, cancel): (&str, &str, &str, &str)) -> Option<(bool, bool)> {
    let width = (ui.window_size().0 - 72.0).clamp(240.0, 500.0);
    let height = (ui.window_size().1 * 0.42).clamp(90.0, 290.0);
    ui.dialog(key).title(title).children(|ui| {
        ui.column().w(width).gap(14).children(|ui| {
            ui.scroll().w_fill().max_h(height).pr(6).gap(6).children(|ui| {
                for paragraph in description.lines().filter(|line| !line.trim().is_empty()) {
                    ui.text(paragraph).w_fill().selectable();
                }
            });
            ui.flow().w_fill().gap(8).justify_end().children(|ui| {
                let back = ui.button(cancel).outline().response();
                ui.focus_on_open(&back);
                let discard = ui.button(confirm).danger().clicked();
                if back.clicked() || discard { ui.close_dialog(key); }
                (back.clicked(), discard)
            })
        })
    })
}

/// 区分未保存数据和仍在运行的任务。
fn close_copy<'a>(state: &'a UiViewState, palette: &UiPalette) -> (&'static str, &'a str, &'static str, &'static str) {
    let quit = state.workspace_windows.is_empty() || state.workspace_quit_all;
    if let Some(notice) = state.close_notice.as_deref() {
        let title = if state.demo_mode { palette.t("演示会话", "Demo session") }
            else { palette.t("自动保存遇到问题", "Automatic save needs attention") };
        let discard = if quit { palette.t("放弃并退出", "Discard and quit") }
            else { palette.t("放弃并关闭窗口", "Discard and close window") };
        (title, notice, discard, palette.t("返回并保留修改", "Go back and keep changes"))
    } else {
        let confirm = if quit { palette.t("停止任务并退出", "Stop tasks and quit") }
            else { palette.t("停止任务并关闭窗口", "Stop tasks and close window") };
        (palette.t("后台任务尚未完成", "Background tasks are running"),
         palette.t("还有后台任务正在处理。选择返回可继续等待，选择关闭将中止这些任务。", "Background work is still running. Go back to wait for it, or stop it to close."),
         confirm, palette.t("返回等待", "Go back and wait"))
    }
}

/// 将状态布尔值同步到 CPUI 命名对话框开关。
pub(crate) fn sync_dialog_flag(ui: &mut Ui<'_>, key: &str, open: bool) {
    if open && !ui.is_dialog_open(key) {
        ui.open_dialog(key);
    } else if !open && ui.is_dialog_open(key) {
        ui.close_dialog(key);
    }
}
