//! 右侧文献详情面板辅助块：完整 16 字段编辑入口与多附件全生命周期列表。

use crate::detail_edit_full::render_full_edit_form;
use crate::integration_state::IntegrationAction;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::PaperAttachmentView;
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};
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
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_attachments_header(ui, palette, paper, actions);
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

/// 渲染附件区头部与「+ 添加」「获取 PDF」按钮。
fn render_attachments_header(
    ui: &mut Ui<'_>, palette: &UiPalette,
    paper: &PaperRowView,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(palette.t("附件与阅读", "Files")).text_sm().font_semibold().muted();
        ui.spacer();
        if ui
            .button(palette.t("+ 添加", "+ Add"))
            .ghost()
            .small()
            .tooltip("添加本地 PDF / EPUB / 补充材料到该文献")
            .clicked()
        {
            actions.push(UiAction::RequestAttachFilesToPaper(paper.id.clone()));
        }
        if ui
            .button(palette.t("获取 PDF", "Get PDF"))
            .icon(IconName::Download)
            .ghost()
            .small()
            .tooltip("通过 OpenAlex / Semantic Scholar 获取开放获取 PDF 并挂载")
            .clicked()
        {
            actions.push(UiAction::Integration(IntegrationAction::FetchPaperOaPdf(paper.id.clone())));
        }
    });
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
    let display = if att.file_name.trim().is_empty() { "未命名附件" } else { att.file_name.as_str() };
    let (_, row_resp) = ui
        .row()
        .w_fill()
        .px(6)
        .py(3)
        .gap(4)
        .rounded(7)
        .bg(palette.surface_2)
        .hover(|s| s.bg(palette.accent_soft))
        .overflow_hidden()
        .items_center()
        .children_with_response(|ui| {
            render_attachment_badges(ui, badge, att, palette);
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
            render_attachment_row_icons(ui, paper_id, att, actions);
        });
    render_attachment_context_menu(ui, &row_resp, paper_id, att, actions);
}

/// 渲染附件类型徽标与主 PDF / 云端未下载标记。
fn render_attachment_badges(
    ui: &mut Ui<'_>,
    badge: &str,
    att: &PaperAttachmentView,
    palette: &UiPalette,
) {
    ui.row().px(5).py(1).rounded(4).bg(palette.accent_soft).children(|ui| {
        ui.text(badge).text_size(10.5).font_semibold().text_color(palette.accent_text);
    });
    if att.is_primary {
        ui.row().px(4).py(1).rounded(4).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("主", "Main")).text_size(10.5).font_semibold().text_color(palette.bar_fill);
        });
    } else if !att.is_local && !att.cloud_name.is_empty() {
        ui.row().px(4).py(1).rounded(4).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("云端", "Cloud")).text_size(10.5).text_color(palette.amber_text);
        });
    }
}

/// 渲染单条附件右侧紧凑操作图标按钮（定位、外部打开、设为主 PDF、移除）。
fn render_attachment_row_icons(
    ui: &mut Ui<'_>,
    paper_id: &PaperId,
    att: &PaperAttachmentView,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("定位").icon(IconName::FolderOpen).icon_only().ghost().small().tooltip("定位文件夹").clicked() {
        actions.push(UiAction::RevealAttachmentInFolder {
            paper_id: paper_id.clone(),
            attachment_id: Some(att.id.clone()),
        });
    }
    if ui.button("外部").icon(IconName::ExternalLink).icon_only().ghost().small().tooltip("外部程序打开").clicked() {
        actions.push(UiAction::OpenAttachmentExternal {
            paper_id: paper_id.clone(),
            attachment_id: Some(att.id.clone()),
        });
    }
    if att.kind == "pdf"
        && !att.is_primary
        && ui.button("主").ghost().small().tooltip("设为主 PDF").clicked()
    {
        actions.push(UiAction::SetPrimaryAttachment {
            paper_id: paper_id.clone(),
            attachment_id: att.id.clone(),
        });
    }
    if ui.button("移除").icon(IconName::Trash).icon_only().ghost().small().tooltip("移除附件（不删原文件）").clicked() {
        actions.push(UiAction::RemoveAttachment {
            paper_id: paper_id.clone(),
            attachment_id: att.id.clone(),
        });
    }
}

/// 为单条附件行绑定右键上下文菜单。
fn render_attachment_context_menu(
    ui: &mut Ui<'_>,
    row_resp: &cpui::Response,
    paper_id: &PaperId,
    att: &PaperAttachmentView,
    actions: &mut Vec<UiAction>,
) {
    ui.context_menu(row_resp).children(|ui| {
        if ui.menu_item("打开附件").icon(IconName::FileOpen).clicked() {
            actions.push(UiAction::OpenAttachment {
                paper_id: paper_id.clone(),
                attachment_id: att.id.clone(),
            });
        }
        if ui.menu_item("外部程序打开").icon(IconName::ExternalLink).clicked() {
            actions.push(UiAction::OpenAttachmentExternal {
                paper_id: paper_id.clone(),
                attachment_id: Some(att.id.clone()),
            });
        }
        if ui.menu_item("定位文件夹").icon(IconName::FolderOpen).clicked() {
            actions.push(UiAction::RevealAttachmentInFolder {
                paper_id: paper_id.clone(),
                attachment_id: Some(att.id.clone()),
            });
        }
        if att.kind == "pdf"
            && !att.is_primary
            && ui.menu_item("设为主 PDF").icon(IconName::Check).clicked()
        {
            actions.push(UiAction::SetPrimaryAttachment {
                paper_id: paper_id.clone(),
                attachment_id: att.id.clone(),
            });
        }
        ui.menu_separator();
        if ui.menu_item("移除附件（保留磁盘文件）").icon(IconName::Trash).danger().clicked() {
            actions.push(UiAction::RemoveAttachment {
                paper_id: paper_id.clone(),
                attachment_id: att.id.clone(),
            });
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
