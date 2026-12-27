//! 文献表右键菜单在打开时记录实际作用目标。

use crate::governance_types::{BulkField, GovAction, PaperBatchChange};
use crate::integration_state::IntegrationAction;
use crate::state::{PaperRowView, UiAction};
use crate::state_types::{CitationStyle, FolderItemView};
use cpui::{IconName, Response, Ui};
use litboard_types::PaperId;
use std::{collections::BTreeSet, sync::Arc};

/// 主行右键菜单可用的文献与目录。
pub(crate) struct RowMenuSource<'a> {
    pub(crate) palette: &'a crate::UiPalette,
    pub(crate) checked: &'a BTreeSet<PaperId>,
    pub(crate) papers: &'a [PaperRowView],
    pub(crate) folders: &'a [FolderItemView],
}

struct Targets {
    primary: PaperId,
    ids: Vec<PaperId>,
    common_folders: Vec<String>,
}

impl Targets {
    /// 只在打开菜单时复制选区与共同目录。
    fn capture(paper: &PaperRowView, source: &RowMenuSource<'_>) -> Self {
        let ids = if source.checked.contains(&paper.id) {
            source.checked.iter().cloned().collect()
        } else {
            vec![paper.id.clone()]
        };
        let mut common_folders = paper.folder_ids.clone();
        if ids.len() > 1 && !common_folders.is_empty() {
            let mut matched = 0;
            for row in source.papers.iter().filter(|p| source.checked.contains(&p.id)) {
                matched += 1;
                common_folders.retain(|id| row.folder_ids.contains(id));
            }
            if matched != ids.len() {
                common_folders.clear();
            }
        }
        Self { primary: paper.id.clone(), ids, common_folders }
    }

    /// 提交冻结选区的预览请求。
    fn review(&self, change: PaperBatchChange, actions: &mut Vec<UiAction>) {
        actions.push(UiAction::Governance(GovAction::ReviewPaperChange {
            ids: self.ids.clone(), change,
        }));
    }
}

/// 右键打开时冻结选区，避免虚拟行换位后改错文献。
pub(crate) fn render_row_context_menu(
    ui: &mut Ui<'_>, response: &Response, paper: &PaperRowView,
    source: &RowMenuSource<'_>, actions: &mut Vec<UiAction>,
) {
    ui.context_menu(response).children(|ui| {
        let targets = ui.local_mut("paper-context-targets", || None, |targets| {
            if response.secondary_clicked() { *targets = None; }
            Arc::clone(targets.get_or_insert_with(|| Arc::new(Targets::capture(paper, source))))
        });
        if paper.id != targets.primary {
            return;
        }
        if targets.ids.len() > 1 {
            let count = targets.ids.len();
            let label = if source.palette.language == crate::UiLanguage::EnUs {
                format!("{count} papers selected")
            } else { format!("已选 {count} 篇文献") };
            ui.menu_item(label).disabled(true);
            ui.menu_separator();
        }
        if !paper.deleted {
            render_active_menu(ui, paper, &targets, source, actions);
        }
        render_delete_menu(ui, &targets, paper.deleted, source.palette, actions);
    });
}

/// 渲染选区治理与主行单篇操作。
fn render_active_menu(
    ui: &mut Ui<'_>, paper: &PaperRowView, targets: &Targets,
    source: &RowMenuSource<'_>, actions: &mut Vec<UiAction>,
) {
    let palette = source.palette;
    let folders = source.folders;
    render_open_items(ui, paper, palette, actions);
    render_status_items(ui, targets, palette, actions);
    if ui.menu_item(palette.t("添加标签…", "Add tags…")).icon(IconName::Tag).clicked() {
        actions.push(UiAction::Governance(GovAction::BeginPaperEdit {
            ids: targets.ids.clone(), field: BulkField::AddTags,
        }));
    }
    ui.submenu(palette.t("归入文件夹", "File in folder")).icon(IconName::Folder).children(|ui| {
        if folders.is_empty() {
            ui.menu_item(palette.t("暂无文件夹", "No folders")).disabled(true);
        }
        render_folder_items(ui, targets, folders, "", 0, actions);
    });
    if ui.menu_item(palette.t("构建引文网络", "Build citation network")).icon(IconName::Quote).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraphForPapers(
            targets.ids.iter().map(ToString::to_string).collect(),
        )));
    }
    crate::export_target::export_menu(ui, palette.language, || crate::ExportTarget::Papers(targets.ids.clone()), actions);
    render_enrich_items(ui, targets, palette, actions);
    ui.menu_separator();
}

/// 显示两个明确的阅读状态操作。
fn render_status_items(ui: &mut Ui<'_>, targets: &Targets, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    for (status, label) in [("reading", palette.t("标记为在读", "Mark as reading")), ("unread", palette.t("标记为未读", "Mark as unread"))] {
        if ui.menu_item(label).icon(IconName::Check).clicked() {
            actions.push(UiAction::Governance(GovAction::ApplyPaperChange {
                ids: targets.ids.clone(), change: PaperBatchChange::Edit([(BulkField::Status, status.into())].into()),
            }));
        }
    }
}

/// 根据层级排列目录，已全部归入时允许移出。
fn render_folder_items(
    ui: &mut Ui<'_>, targets: &Targets, folders: &[FolderItemView],
    parent: &str, depth: usize, actions: &mut Vec<UiAction>,
) {
    if depth > folders.len() {
        return;
    }
    for folder in folders.iter().filter(|folder| folder.parent_id == parent) {
        let assigned = targets.common_folders.contains(&folder.id);
        let label = format!("{}{}", "  ".repeat(depth), folder.name);
        if ui.menu_item(label).icon(IconName::Folder).checked(assigned).clicked() {
            actions.push(UiAction::Governance(GovAction::ApplyPaperChange {
                ids: targets.ids.clone(), change: PaperBatchChange::Folder { id: folder.id.clone(), add: !assigned },
            }));
        }
        render_folder_items(ui, targets, folders, &folder.id, depth + 1, actions);
    }
}

/// 为冻结范围提供补全与强制重查。
fn render_enrich_items(ui: &mut Ui<'_>, targets: &Targets, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    for (label, force) in [(palette.t("补全元数据…", "Fill missing metadata…"), false), (palette.t("强制重查元数据…", "Force metadata refresh…"), true)] {
        if ui.menu_item(label).icon(IconName::FileSearch).clicked() {
            targets.review(PaperBatchChange::Enrich { force }, actions);
        }
    }
}

/// 保留主行的单篇阅读、附件、索引与引文入口。
fn render_open_items(ui: &mut Ui<'_>, p: &PaperRowView, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    let id = &p.id;
    for (label, icon, action) in [
        (palette.t("打开阅读标签", "Open in reader"), IconName::FileOpen, UiAction::OpenPaperReader(id.clone())),
        (palette.t("在新窗口打开阅读器", "Open reader in new window"), IconName::WindowRestore,
            UiAction::Workspace(crate::WorkspaceAction::OpenPaperInNewWindow(id.clone()))),
        (palette.t("外部程序打开", "Open externally"), IconName::ExternalLink, UiAction::OpenAttachmentExternal { paper_id: id.clone(), attachment_id: None }),
        (palette.t("打开所在位置", "Show in folder"), IconName::FolderOpen, UiAction::RevealAttachmentInFolder { paper_id: id.clone(), attachment_id: None }),
        (palette.t("添加附件…", "Add files…"), IconName::Paperclip, UiAction::RequestAttachFilesToPaper(id.clone())),
        (palette.t("构建全文索引", "Index full text"), IconName::FileSearch, UiAction::BuildPaperFulltext(id.clone())),
    ] {
        if ui.menu_item(label).icon(icon).clicked() {
            actions.push(action);
        }
    }
    if ui.menu_item(palette.t("快速详情抽屉", "Quick details")).icon(IconName::PanelRight).clicked() {
        actions.push(UiAction::SelectPaper(Some(id.clone())));
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
    if ui.menu_item(palette.t("复制国标引文 (GB/T 7714)", "Copy GB/T 7714 citation")).icon(IconName::Quote).clicked() {
        actions.push(UiAction::CopyFormattedCitation(id.clone(), CitationStyle::Gbt7714));
    }
    if ui.menu_item(palette.t("复制引用键", "Copy citekey")).icon(IconName::Copy).clicked() {
        actions.push(UiAction::CopyCitation(p.citekey.clone()));
    }
    ui.menu_separator();
}

/// 恢复或确认删除当前冻结范围。
fn render_delete_menu(ui: &mut Ui<'_>, targets: &Targets, in_trash: bool, palette: &crate::UiPalette, actions: &mut Vec<UiAction>) {
    if in_trash && ui.menu_item(palette.t("恢复文献", "Restore papers")).icon(IconName::Undo).clicked() {
        actions.push(UiAction::Governance(GovAction::ApplyPaperChange {
            ids: targets.ids.clone(), change: PaperBatchChange::Restore,
        }));
    }
    let label = if in_trash { palette.t("彻底删除", "Delete permanently") } else { palette.t("移入回收站", "Move to Trash") };
    if ui.menu_item(label).icon(IconName::Trash).danger().clicked() {
        actions.push(UiAction::Governance(GovAction::RequestDeletePapers {
            ids: targets.ids.clone(), permanent: in_trash,
        }));
    }
}
