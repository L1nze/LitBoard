//! Zotero 核对报告的统计、分页明细与保存入口。

use super::*;
use crate::settings_state::{SettingsViewState, ZoteroReportRow};

const PAGE_SIZE: usize = 20;

/// 展示Zotero报告状态、统计与明细并提供保存入口。
pub(super) fn render_report(ui: &mut Ui<'_>, state: &mut SettingsViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let Some(report) = state.zotero_report.as_ref() else { return };
    let operation = if report.operation == "cloud-migration" { palette.t("Zotero 云端附件迁移报告", "Zotero cloud attachment migration report") } else { palette.t("Zotero 本地导入报告", "Zotero local import report") };
    let status = match report.status.as_str() { "completed" => palette.t("已完成", "Completed"), "partial" => palette.t("处理完成，需核对明细", "Finished. Review details."), _ => palette.t("未完成", "Incomplete") };
    ui.column().w_fill().p(8).gap(6).rounded(7).bg(palette.surface_2).children(|ui| {
        ui.text(format_args!("{operation} · {status}")).font_semibold();
        ui.row().w_fill().gap(8).children(|ui| {
            let label = if state.zotero_report_open { palette.t("收起明细", "Hide details") } else { palette.t("查看明细", "View details") };
            if ui.button(label).outline().small().clicked() { state.zotero_report_open = !state.zotero_report_open; }
            if ui.button(palette.t("保存 JSON 报告", "Save JSON report")).primary().small().clicked() { actions.push(UiAction::Settings(SettingsAction::ExportZoteroReport)); }
        });
        if state.zotero_report_open {
            ui.flow().w_fill().gap(10).children(|ui| {
                for (key, count) in &report.counts { ui.text(format_args!("{} {}", count_label(key, palette), count)).text_sm(); }
            });
            render_rows(ui, &report.rows, &mut state.zotero_report_page, palette);
        }
    });
}

/// 分页呈现报告明细及所属文献并处理翻页。
fn render_rows(ui: &mut Ui<'_>, rows: &[ZoteroReportRow], page: &mut usize, palette: &UiPalette) {
    if rows.is_empty() { ui.text(palette.t("没有需要核对的明细", "No details to review")).text_sm().muted(); return; }
    let pages = rows.len().div_ceil(PAGE_SIZE);
    *page = (*page).min(pages - 1);
    for row in rows.iter().skip(*page * PAGE_SIZE).take(PAGE_SIZE) {
        ui.text(format_args!("{} · {} {}", count_label(&row.category, palette), entity_label(&row.entity, palette), row.key)).text_sm().font_semibold();
        if !row.parent_key.is_empty() { ui.text(format_args!("{} {}", palette.t("所属文献", "Parent paper"), row.parent_key)).text_sm().muted(); }
        ui.text(&row.detail).text_sm();
    }
    ui.row().gap(8).items_center().children(|ui| {
        if ui.button(palette.t("上一页", "Previous")).small().disabled(*page == 0).clicked() { *page -= 1; }
        let current = *page + 1;
        let total = rows.len();
        let page_label = if palette.language == crate::UiLanguage::EnUs { format!("Page {current} / {pages} · {total} items") }
            else { format!("{current} / {pages} 页，共 {total} 项") };
        ui.text(page_label).text_sm().muted();
        if ui.button(palette.t("下一页", "Next")).small().disabled(*page + 1 >= pages).clicked() { *page += 1; }
    });
}

/// 将Zotero核对报告的实体类型映射为中文名称。
fn entity_label<'a>(key: &'a str, palette: &UiPalette) -> &'a str {
    match key {
        "paper" => palette.t("文献", "Paper"), "attachment" => palette.t("附件", "Attachment"), "annotation" => palette.t("批注", "Annotation"), "note" => palette.t("笔记", "Note"),
        "creator" => palette.t("创作者", "Creator"), "tag" => palette.t("标签", "Tag"), "operation" => palette.t("任务", "Operation"), "fulltext" => palette.t("全文索引", "Full-text index"), _ => key,
    }
}

/// 将报告的统计项及差异类别映射为中文名称。
fn count_label<'a>(key: &'a str, palette: &UiPalette) -> &'a str {
    match key {
        "sourcePapers" => palette.t("源文献", "Source papers"), "papersAdded" => palette.t("新增文献", "Papers added"), "papersFilled" => palette.t("补缺文献", "Papers filled in"),
        "attachmentsAdded" => palette.t("新增附件记录", "Attachment records added"), "annotationsAdded" => palette.t("新增批注", "Annotations added"), "notesAdded" => palette.t("新增笔记", "Notes added"),
        "foldersAdded" => palette.t("新增文件夹", "Folders added"), "metadataUnchanged" => palette.t("元数据无需补缺", "Metadata unchanged"), "downloaded" => palette.t("已恢复 PDF", "PDFs restored"),
        "existing" => palette.t("本机已存在", "Already local"), "missing" => palette.t("缺失", "Missing"), "failed" => palette.t("失败", "Failed"), "unconverted" => palette.t("未完全转换", "Partially converted"),
        "skipped" => palette.t("跳过", "Skipped"), "conflict" => palette.t("字段差异", "Field differences"), "restored" => palette.t("已补齐", "Restored"), "not_committed" => palette.t("未提交", "Uncommitted"),
        "not_migrated" => palette.t("未恢复", "Unrestored"), "rate_limited" => palette.t("限流暂停", "Paused due to rate limits"), "indexFailed" => palette.t("全文索引失败", "Full-text indexing failed"), _ => key,
    }
}
