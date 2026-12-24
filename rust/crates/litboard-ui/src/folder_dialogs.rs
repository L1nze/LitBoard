//! 文件夹重命名和整棵子树删除确认。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::{FolderDeleteReview, GovAction};
use crate::state::{UiAction, UiViewState};
use crate::state_actions::SelectionAction;
use cpui::Ui;
use crate::research_view::t;

/// 渲染目录管理确认弹窗。
pub(super) fn render_folder_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    render_rename(ui, state, actions);
    render_delete(ui, state, actions);
}

/// 重命名只在确定后提交。
fn render_rename(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-rename-folder", |ui| {
        sync_dialog_flag(ui, "rename-folder", state.gov.folder_rename.is_some());
        let mut done = false;
        ui.dialog("rename-folder")
            .title(t(state.language, "重命名文件夹", "Rename folder"))
            .children(|ui| {
                if let Some((id, name)) = &mut state.gov.folder_rename {
                    done = rename_body(ui, state.language, id, name, actions);
                }
            });
        if done || ui.dialog_dismissed("rename-folder") {
            ui.close_dialog("rename-folder");
            state.gov.folder_rename = None;
        }
    });
}

/// 渲染重命名表单，仅确认有效名称时提交动作。
fn rename_body(ui: &mut Ui<'_>, lang: crate::UiLanguage, id: &str, name: &mut String, actions: &mut Vec<UiAction>) -> bool {
    let mut done = false;
    let input = ui.text_input(name).w(300).response();
    ui.focus_on_open(&input);
    let submit = input.submitted();
    ui.row().justify_end().gap(8).children(|ui| {
        if ui.button(t(lang, "取消", "Cancel")).ghost().clicked() {
            done = true;
        }
        if (ui.button(t(lang, "确定", "Confirm")).primary().clicked() || submit) && !name.trim().is_empty() {
            actions.push(UiAction::Governance(GovAction::RenameFolder {
                id: id.to_owned(),
                name: name.clone(),
            }));
            done = true;
        }
    });
    done
}

/// 删除整个目录树，取消时不产生写入动作。
fn render_delete(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-delete-folder", |ui| {
        sync_dialog_flag(ui, "delete-folder", state.gov.folder_delete.is_some());
        let mut done = false;
        ui.dialog("delete-folder")
            .title(t(state.language, "删除文件夹", "Delete folder"))
            .children(|ui| {
                if let Some(review) = &state.gov.folder_delete {
                    done = delete_body(ui, state.language, review, actions);
                }
            });
        if done || ui.dialog_dismissed("delete-folder") {
            ui.close_dialog("delete-folder");
            state.gov.folder_delete = None;
        }
    });
}

/// 展示目录树删除影响并处理确认或取消操作。
fn delete_body(ui: &mut Ui<'_>, lang: crate::UiLanguage, review: &FolderDeleteReview, actions: &mut Vec<UiAction>) -> bool {
    let mut done = false;
    ui.column().w(340).gap(10).children(|ui| {
        let names = review.names.iter().take(3).map(|name| {
            format!("{}{name}{}", t(lang, "「", "“"), t(lang, "」", "”"))
        }).collect::<Vec<_>>().join(t(lang, "、", ", "));
        let suffix = if review.names.len() > 3 { t(lang, "等", " and others") } else { "" };
        let count = review.target_ids.len();
        ui.text(if lang == crate::UiLanguage::EnUs {
            format!("Delete {names}{suffix} and their subfolders ({count} total)? Papers, files and notes will be kept.")
        } else { format!("删除{names}{suffix}及所含子文件夹（共 {count} 个）？文献、附件与笔记会保留。") });
        ui.row().justify_end().gap(8).children(|ui| {
            if ui.button(t(lang, "取消", "Cancel")).ghost().clicked() { done = true; }
            if ui.button(t(lang, "删除", "Delete")).danger().clicked() {
                actions.push(UiAction::Selection(SelectionAction::DeleteFolders {
                    roots: review.root_ids.clone(), targets: review.target_ids.clone(),
                }));
                done = true;
            }
        });
    });
    done
}
