//! 右侧文献详情面板辅助块：完整 16 字段编辑入口与多附件全生命周期列表。

use crate::detail_edit_full::render_full_edit_form;
use crate::governance_types::GovAction;
use crate::paper_row::render_availability;
use crate::integration_state::IntegrationAction;
use crate::right_panel::DetailSection;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::PaperAttachmentView;
use crate::theme::UiPalette;
use cpui::{CursorIcon, Font, FontWeight, IconName, Ui};
use litboard_types::PaperId;

/// 渲染文献详情完整 16 字段行内编辑表单。
pub(crate) fn render_inline_edit_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    render_full_edit_form(ui, state, actions);
}

/// 渲染附件及阅读入口。
pub(crate) fn render_attachments_block(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let section = DetailSection::Attachments;
    let open = section.is_open(state);
    section.group(ui, |ui| {
        render_attachments_header(ui, palette, paper, open, actions);
        if open { render_attachment_contents(ui, paper, palette, actions); }
    });
}

/// 展开后显示附件和阅读入口。
fn render_attachment_contents(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if paper.attachments.is_empty() {
        if ui.button(palette.t("打开阅读器", "Open reader")).icon(IconName::FileOpen).outline().small().w_fill().clicked() {
            actions.push(UiAction::OpenPaperReader(paper.id.clone()));
        }
        return;
    }
    for att in &paper.attachments {
        render_single_attachment_row(ui, &paper.id, att, palette, actions);
    }
}

/// 右对齐附件区的新建、获取与重命名。
fn render_attachments_header(
    ui: &mut Ui<'_>, palette: &UiPalette,
    paper: &PaperRowView, open: bool,
    actions: &mut Vec<UiAction>,
) {
    let labels = [palette.t("附件与阅读", "Files"), palette.t("添加附件", "Attach file"), palette.t("获取 PDF", "Get PDF")];
    let rename = !paper.deleted && paper.attachments.iter().any(|att| att.is_primary && att.is_local);
    let compact = attachment_header_compact(ui, labels, rename);
    DetailSection::Attachments.heading(ui, labels[0], open, actions, |ui, actions| {
        let add = ui.button(labels[1]).icon(IconName::Plus).ghost().small();
        if (if compact { add.icon_only() } else { add }).tooltip(palette.t("添加本地 PDF、EPUB 或补充材料", "Attach a local PDF, EPUB or supplement")).clicked() {
            actions.push(UiAction::RequestAttachFilesToPaper(paper.id.clone()));
        }
        let get = ui.button(labels[2]).icon(IconName::Download).ghost().small();
        if (if compact { get.icon_only() } else { get }).tooltip(palette.t("查找可公开获取的 PDF", "Find an open access PDF")).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::FetchPaperOaPdf(paper.id.clone())));
        }
        render_rename_primary(ui, paper, palette, actions);
    });
}

/// 按真实字宽为附件标题保留横向空间。
fn attachment_header_compact(ui: &mut Ui<'_>, [title, add, get]: [&str; 3], rename: bool) -> bool {
    let width = ui.available_width();
    let theme = ui.theme();
    let fonts = ui.font_system();
    let font = Font::ui(theme.font_size_sm);
    let title = fonts.measure(font.weight(FontWeight::SEMIBOLD), title);
    let labels = fonts.measure(font, add) + fonts.measure(font, get);
    let decorations = 2.0 * (theme.font_size_sm + 2.0 + theme.spacing * 3.25);
    let rename_width = if rename { theme.control_height_sm + 6.0 } else { 0.0 };
    width < title + labels + decorations + rename_width + 42.0
}

/// 在附件工具区重命名主文件。
fn render_rename_primary(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let label = palette.t("按模板重命名", "Rename by template");
    if let Some(att) = paper.attachments.iter().find(|att| att.is_primary && att.is_local)
        && !paper.deleted && ui.button(label).icon(IconName::Edit).icon_only().ghost().small().tooltip(label).clicked()
    {
        actions.push(UiAction::Governance(GovAction::RequestPaperRename {
            paper_id: paper.id.clone(), attachment_id: att.id.clone(),
        }));
    }
}

/// 渲染单条附件行（类型徽标、主/云端标记、点击直开、快捷图标与右键菜单）。
fn render_single_attachment_row(
    ui: &mut Ui<'_>,
    paper_id: &PaperId,
    att: &PaperAttachmentView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let badge = attachment_kind_badge(&att.kind);
    let display = if att.file_name.trim().is_empty() { palette.t("未命名附件", "Untitled file") } else { att.file_name.as_str() };
    let (_, row_resp) = ui
        .row()
        .w_fill()
        .px(3)
        .py(2)
        .gap(4)
        .rounded(7)
        .hover(|s| s.bg(palette.surface_2))
        .overflow_hidden()
        .items_center()
        .children_with_response(|ui| {
            render_attachment_badges(ui, badge, att, palette);
            render_attachment_name(ui, display, paper_id, att, actions);
            render_attachment_row_icons(ui, paper_id, att, palette, actions);
        });
    render_attachment_context_menu(ui, &row_resp, paper_id, att, palette, actions);
}

/// 渲染附件类型徽标与主 PDF / 云端未下载标记。
fn render_attachment_badges(
    ui: &mut Ui<'_>,
    badge: &str,
    att: &PaperAttachmentView,
    palette: &UiPalette,
) {
    ui.row().px(5).py(1).rounded(4).bg(palette.surface_2).children(|ui| {
        ui.text(badge).text_size(10.5).font_semibold().text_color(palette.text_secondary);
    });
    if att.is_primary {
        ui.row().px(4).py(1).rounded(4).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("主", "Main")).text_size(10.5).font_semibold().text_color(palette.text_secondary);
        });
    }
    if !att.is_local { render_availability(ui, att, palette); }
}

/// 渲染单条附件右侧紧凑操作图标按钮（定位、外部打开、设为主 PDF、移除）。
fn render_attachment_row_icons(
    ui: &mut Ui<'_>,
    paper_id: &PaperId,
    att: &PaperAttachmentView,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if ui.button(palette.t("定位", "Show")).icon(IconName::FolderOpen).icon_only().ghost().small().tooltip(palette.t("定位文件夹", "Show in folder")).clicked() {
        actions.push(UiAction::RevealAttachmentInFolder {
            paper_id: paper_id.clone(),
            attachment_id: Some(att.id.clone()),
        });
    }
    if ui.button(palette.t("外部", "External")).icon(IconName::ExternalLink).icon_only().ghost().small().tooltip(palette.t("外部程序打开", "Open externally")).clicked() {
        actions.push(UiAction::OpenAttachmentExternal {
            paper_id: paper_id.clone(),
            attachment_id: Some(att.id.clone()),
        });
    }
    render_attachment_management(ui, paper_id, att, palette, actions);
}

/// 为详情和表格子行绑定相同的附件菜单。
pub(crate) fn render_attachment_context_menu(
    ui: &mut Ui<'_>, row_resp: &cpui::Response, paper_id: &PaperId,
    att: &PaperAttachmentView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.context_menu(row_resp).children(|ui| {
        for (label, icon, action) in [
            (palette.t("打开附件", "Open file"), IconName::FileOpen, UiAction::OpenAttachment { paper_id: paper_id.clone(), attachment_id: att.id.clone() }),
            (palette.t("外部程序打开", "Open externally"), IconName::ExternalLink, UiAction::OpenAttachmentExternal { paper_id: paper_id.clone(), attachment_id: Some(att.id.clone()) }),
            (palette.t("定位文件夹", "Show in folder"), IconName::FolderOpen, UiAction::RevealAttachmentInFolder { paper_id: paper_id.clone(), attachment_id: Some(att.id.clone()) }),
        ] {
            if ui.menu_item(label).icon(icon).disabled(!att.is_local).clicked() { actions.push(action); }
        }
        if matches!(att.kind.as_str(), "pdf" | "epub")
            && ui.menu_item(palette.t("在新窗口打开", "Open in new window")).icon(IconName::WindowRestore).disabled(!att.is_local).clicked() {
            actions.push(UiAction::Workspace(crate::WorkspaceAction::OpenReaderInNewWindow {
                paper_id: paper_id.clone(), file_id: att.id.clone(),
            }));
        }
        if att.kind == "pdf" && !att.is_primary && ui.menu_item(palette.t("设为主 PDF", "Set as primary PDF")).icon(IconName::Check).clicked() {
            actions.push(UiAction::SetPrimaryAttachment { paper_id: paper_id.clone(), attachment_id: att.id.clone() });
        }
        ui.menu_separator();
        if ui.menu_item(palette.t("移除附件（保留磁盘文件）", "Remove attachment (keep local file)")).icon(IconName::Trash).danger().clicked() {
            actions.push(UiAction::Governance(GovAction::RequestAttachmentRemove {
                paper_id: paper_id.clone(), attachment_id: att.id.clone(),
            }));
        }
    });
}

/// 将附件类型枚举映射为短徽标文本（`PDF` / `EPUB` / `SNAPSHOT` / `SUPP`）。
fn attachment_kind_badge(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "pdf" => "PDF",
        "epub" => "EPUB",
        "snapshot" => "SNAPSHOT",
        _ => "SUPP",
    }
}

/// 用原文件名显示可打开的附件。
fn render_attachment_name(ui: &mut Ui<'_>, display: &str, paper_id: &PaperId, att: &PaperAttachmentView, actions: &mut Vec<UiAction>) {
    let (_, name_resp) = ui.row().w_fill().py(2).overflow_hidden().items_center().children_with_response(|ui| {
        ui.text(display).text_sm().w_fill().truncate();
    });
    ui.tooltip(&name_resp, display);
    if name_resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if name_resp.clicked() {
        actions.push(UiAction::OpenAttachment {
            paper_id: paper_id.clone(),
            attachment_id: att.id.clone(),
        });
    }
}

/// 提供主附件切换和移除入口。
fn render_attachment_management(ui: &mut Ui<'_>, paper_id: &PaperId, att: &PaperAttachmentView,
    palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if att.kind == "pdf"
        && !att.is_primary
        && ui.button(palette.t("主", "Main")).ghost().small().tooltip(palette.t("设为主 PDF", "Set as primary PDF")).clicked()
    {
        actions.push(UiAction::SetPrimaryAttachment {
            paper_id: paper_id.clone(),
            attachment_id: att.id.clone(),
        });
    }
    if ui.button(palette.t("移除", "Remove")).icon(IconName::Trash).icon_only().ghost().small().tooltip(palette.t("移除附件（不删原文件）", "Remove attachment and keep the local file")).clicked() {
        actions.push(UiAction::RemoveAttachment {
            paper_id: paper_id.clone(),
            attachment_id: att.id.clone(),
        });
    }
}
