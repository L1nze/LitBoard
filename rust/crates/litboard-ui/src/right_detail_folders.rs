//! 详情中按完整路径查找、切换和新建目录归属。

use crate::governance_types::GovAction;
use crate::right_panel::DetailSection;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::FolderItemView;
use cpui::{Font, IconName, Ui};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
struct Picker {
    open: bool,
    query: String,
    name: String,
    parent_id: String,
}

struct FolderChoice<'a> {
    folder: &'a FolderItemView,
    path: String,
    depth: usize,
}

/// 在详情中展示已归入目录和分层管理入口。
pub(super) fn render(ui: &mut Ui<'_>, state: &UiViewState, paper: &PaperRowView, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    let section = DetailSection::Folders;
    let open = section.is_open(state);
    ui.key(("paper-folder-picker", &paper.id), |ui| {
        let mut picker = ui.local_mut("picker", Picker::default, |picker| picker.clone());
        section.group(ui, |ui| {
            section.heading(ui, palette.t("所在文件夹", "Folders"), open, actions, |ui, _| {
                let label = if picker.open { palette.t("收起", "Collapse") } else { palette.t("管理归类", "Manage folders") };
                if open && !paper.deleted && ui.button(label).icon(IconName::Folder).ghost().small().clicked() {
                    picker.open = !picker.open;
                }
            });
            if open {
                let choices = folder_choices(&state.folders);
                render_assigned(ui, paper, &choices, actions);
                if picker.open && !paper.deleted {
                    render_picker(ui, &mut picker, paper, &choices, palette, actions);
                }
            }
        });
        ui.local_mut("picker", Picker::default, |previous| *previous = picker);
    });
}

/// 以目录路径识别同名节点，允许直接移出。
fn render_assigned(ui: &mut Ui<'_>, paper: &PaperRowView, choices: &[FolderChoice<'_>], actions: &mut Vec<UiAction>) {
    let width = ui.available_width() - ui.theme().text_size(42);
    ui.flow().w_fill().gap(4).children(|ui| {
        for row in choices.iter().filter(|row| paper.folder_ids.contains(&row.folder.id)) {
            let path = fit_path(ui, &row.path, width);
            let label = if paper.deleted { path } else { format!("{path} ×") };
            if ui.button(label).outline().small().tooltip(&row.path).disabled(paper.deleted).clicked() {
                actions.push(UiAction::TogglePaperFolder(paper.id.clone(), row.folder.id.clone()));
            }
        }
    });
}

/// 显示路径筛选、可勾选目录和新建入口。
fn render_picker(ui: &mut Ui<'_>, picker: &mut Picker, paper: &PaperRowView, choices: &[FolderChoice<'_>], palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    ui.text_input(&mut picker.query).placeholder(palette.t("筛选目录名称或路径", "Filter by name or path")).small().w_fill();
    let query = picker.query.trim().to_lowercase();
    if !choices.is_empty() {
        ui.scroll().max_h(160).children(|ui| {
            for row in choices.iter().filter(|row| row.path.to_lowercase().contains(&query)) {
                render_directory_row(ui, paper, row, actions);
            }
        });
    }
    render_create(ui, picker, paper, choices, palette, actions);
}

/// 按树深度显示目录与成员篇数。
fn render_directory_row(ui: &mut Ui<'_>, paper: &PaperRowView, row: &FolderChoice<'_>, actions: &mut Vec<UiAction>) {
    let mut assigned = paper.folder_ids.contains(&row.folder.id);
    let width = ui.available_width() - ui.theme().text_size(42);
    let path = fit_path(ui, &row.path, width);
    let label = format!("{}{} ({})", "  ".repeat(row.depth.min(3)), path, row.folder.count);
    if ui.checkbox(&mut assigned, label).tooltip(&row.path).changed() {
        actions.push(UiAction::TogglePaperFolder(paper.id.clone(), row.folder.id.clone()));
    }
}

/// 缩短长目录路径时优先显示末级名。
fn fit_path(ui: &Ui<'_>, path: &str, width: f32) -> String {
    let font = Font::ui(ui.theme().font_size_sm);
    if ui.font_system().measure(font, path) <= width { return path.to_owned(); }
    let tail = path.rsplit_once(" / ").map_or_else(|| path.to_owned(), |(_, name)| format!("… / {name}"));
    crate::ai_panel_composer::fit_label(ui, &tail, width.max(0.0))
}

/// 在所选父级创建目录并归入当前文献。
fn render_create(ui: &mut Ui<'_>, picker: &mut Picker, paper: &PaperRowView, choices: &[FolderChoice<'_>], palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    let mut options = vec![(String::new(), palette.t("根目录", "Root").to_owned())];
    options.extend(choices.iter().map(|row| (row.folder.id.clone(), row.path.clone())));
    if !options.iter().any(|(id, _)| *id == picker.parent_id) {
        picker.parent_id.clear();
    }
    ui.select(&mut picker.parent_id, &options).small().w_fill();
    ui.row().w_fill().gap(5).children(|ui| {
        ui.text_input(&mut picker.name).placeholder(palette.t("新文件夹名称", "Folder name")).small().w_fill();
        if ui.button(palette.t("新建并归入", "Create and add")).small().disabled(picker.name.trim().is_empty()).clicked() {
            actions.push(UiAction::Governance(GovAction::CreatePaperFolder {
                paper_id: paper.id.clone(), parent_id: picker.parent_id.clone(), name: picker.name.clone(),
            }));
        }
    });
}

/// 按树序收集完整路径，跳过重复或循环节点。
fn folder_choices(folders: &[FolderItemView]) -> Vec<FolderChoice<'_>> {
    let mut children: HashMap<&str, Vec<&FolderItemView>> = HashMap::new();
    for folder in folders {
        children.entry(&folder.parent_id).or_default().push(folder);
    }
    let mut pending: Vec<_> = children.remove("").unwrap_or_default().into_iter().rev()
        .map(|folder| (folder, folder.name.clone(), 0)).collect();
    let mut choices = Vec::with_capacity(folders.len());
    let mut seen = HashSet::new();
    while let Some((folder, path, depth)) = pending.pop() {
        if !seen.insert(&folder.id) {
            continue;
        }
        if let Some(nested) = children.get(folder.id.as_str()) {
            pending.extend(nested.iter().rev().map(|&child| (child, format!("{path} / {}", child.name), depth + 1)));
        }
        choices.push(FolderChoice { folder, path, depth });
    }
    choices
}
