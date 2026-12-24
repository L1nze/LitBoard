//! 文献表附件子行绘制、状态提示和附件右键入口。

use crate::right_detail_parts::render_attachment_context_menu;
use crate::state::UiAction;
use crate::state_types::PaperAttachmentView;
use crate::theme::UiPalette;
use cpui::{IconName, TableRow, Ui};
use litboard_types::PaperId;

/// 绘制可打开并管理的附件子行。
pub(crate) fn render_attachment_subrow(
    row: &mut TableRow<'_, '_>, paper_id: &PaperId, att: &PaperAttachmentView,
    palette: &UiPalette, extra_cols: (bool, bool, bool, bool), visible: [bool; 8], actions: &mut Vec<UiAction>,
) {
    let (icon, kind) = match att.kind.as_str() {
        "pdf" => (IconName::FileText, "PDF"), "epub" => (IconName::FileOpen, "EPUB"),
        "snapshot" => (IconName::Globe, palette.t("快照", "Snapshot")), _ => (IconName::Paperclip, palette.t("附件", "File")),
    };
    let response = row.response();
    row.cell(|ui| render_subrow_icon(ui, icon, palette));
    row.cell(|ui| {
        let name = if att.file_name.trim().is_empty() { &att.path } else { &att.file_name };
        ui.text(name).text_sm().w_fill().truncate();
        render_attachment_context_menu(ui, &response, paper_id, att, palette, actions);
    });
    if visible[2] { row.cell(|ui| render_availability(ui, att, palette)); }
    if visible[3] { row.cell(|ui| render_kind(ui, kind, att.is_primary, palette)); }
    if visible[4] { row.text(""); }
    if visible[5] { row.text(if att.is_local { palette.t("点击打开", "Open") } else { "" }).muted(); }
    for show in &visible[6..] { if *show { row.text(""); } }
    for show in [extra_cols.0, extra_cols.1, extra_cols.2, extra_cols.3] {
        if show { row.text(""); }
    }
}

/// 标记子行的附属关系与文件类型。
fn render_subrow_icon(ui: &mut Ui<'_>, icon: IconName, palette: &UiPalette) {
    ui.row().w_fill().h(34).gap(2).items_center().children(|ui| {
        ui.row().w(20).h(34).children(|_| {});
        ui.text("↳").text_sm().muted();
        ui.icon(icon).size(13).text_color(palette.accent_text);
    });
}

/// 区分本地附件、仅云端和缺文件。
pub(crate) fn render_availability(ui: &mut Ui<'_>, att: &PaperAttachmentView, palette: &UiPalette) {
    let (icon, color, background, label) = if att.is_local {
        (IconName::Check, palette.green_text, palette.green_soft, palette.t("本地", "Local"))
    } else if att.path.trim().is_empty() && !att.cloud_name.trim().is_empty() {
        (IconName::Cloud, palette.accent_text, palette.accent_soft, palette.t("云端", "Cloud"))
    } else {
        (IconName::Warning, palette.amber_text, palette.amber_soft, palette.t("缺文件", "Missing"))
    };
    ui.row().gap(3).px(5).py(1).rounded(999).bg(background).items_center().children(|ui| {
        ui.icon(icon).size(11).text_color(color);
        ui.text(label).text_size(10).text_color(color);
    });
}

/// 显示附件类型和主 PDF 标志。
fn render_kind(ui: &mut Ui<'_>, kind: &str, primary: bool, palette: &UiPalette) {
    ui.row().gap(4).items_center().children(|ui| {
        ui.row().px(5).py(1).rounded(4).bg(palette.surface_2).children(|ui| { ui.text(kind).text_size(10).muted(); });
        if primary {
            ui.row().px(5).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
                ui.text(palette.t("主", "Main")).text_size(10).text_color(palette.accent_text).font_semibold();
            });
        }
    });
}
