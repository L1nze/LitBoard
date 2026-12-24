//! PDF 内嵌批注与扫描件提示。

use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 显示内嵌批注数量并处理导入或暂不导入操作。
fn render_embedded(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if tab.embedded_annotation_count == 0 { return; }
    ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(8).bg(palette.surface_2).children(|ui| {
        let count = tab.embedded_annotation_count;
        ui.text(format!("{} {count} {}", palette.t("发现", "Found"), palette.t("条内嵌批注，可导入文献库", "embedded annotations to import"))).text_sm();
        ui.spacer();
        for (label, import) in [(palette.t("导入到库", "Import to library"), true), (palette.t("暂不导入", "Dismiss"), false)] {
            if (if import { ui.button(label).primary().small() } else { ui.button(label).ghost().small() }).clicked() {
                actions.push(UiAction::Reader(ReaderAction::ConfirmEmbeddedAnnotations { tab_id: tab.id.clone(), import }));
            }
        }
    });
}

/// 渲染阅读提示。
pub(super) fn render_banners(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if let Some(notice) = &tab.pdfium_notice {
        ui.row().w_fill().px(10).py(5).gap(6).items_center().rounded(8).bg(palette.amber_soft).children(|ui| {
            ui.icon(IconName::Warning).size(14).text_color(palette.amber_text);
            ui.text(notice).text_sm().text_color(palette.amber_text);
        });
    }
    render_embedded(ui, tab, palette, actions);
    if !tab.is_scanned_no_text || tab.ocr_banner_dismissed || tab.ocr_running { return; }
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(9).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.amber_text);
        ui.text(palette.t("本文档缺少文本层（疑似扫描件），划词与全文检索需先识别", "Run OCR to select or search text in this scan.")).text_sm().text_color(palette.amber_text);
        ui.spacer();
        if ui.button(palette.t("OCR 本页", "OCR page")).outline().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false })); }
        if ui.button(palette.t("OCR 全文", "OCR all")).primary().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: true })); }
        if ui.button(palette.t("× 关闭", "Dismiss")).ghost().small().clicked() { actions.push(UiAction::Reader(ReaderAction::DismissOcrBanner { tab_id: tab.id.clone() })); }
    });
}
