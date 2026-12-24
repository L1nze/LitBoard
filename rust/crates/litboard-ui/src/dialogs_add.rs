//! 添加文献弹窗及快速检索、手工录入表单。

use crate::dialogs::sync_dialog_flag;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 打开添加文献弹窗并同步关闭状态。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-add-dialog", |ui| {
        sync_dialog_flag(ui, "add-paper", state.add_dialog_open);
        ui.dialog("add-paper").title(palette.t("添加文献", "Add a paper")).children(|ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                render_lookup(ui, state, palette, actions);
                render_fields(ui, state, palette);
                render_actions(ui, state, palette, actions);
            });
        });
        if ui.dialog_dismissed("add-paper") { state.add_dialog_open = false; }
    });
}

/// 绘制标识或标题检索及服务状态。
fn render_lookup(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.text(palette.t(
        "输入 DOI / arXiv ID / PMID / ISBN / 论文标题，可联网补全：",
        "Look up metadata by DOI, arXiv ID, PMID, ISBN, or title.",
    )).text_sm().muted();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text_input(&mut state.add_draft.quick_input)
            .placeholder(palette.t("DOI、arXiv:1706.03762、PMID、ISBN 或标题…", "DOI, arXiv:1706.03762, PMID, ISBN, or title…"))
            .w_fill().small();
        let busy = state.integrations.enrich.add_lookup_busy;
        let label = if busy { palette.t("检索中…", "Looking up…") } else { palette.t("在线检索补全", "Look up online") };
        if ui.button(label).icon(IconName::Search).outline().small().disabled(busy).clicked() {
            actions.push(UiAction::Integration(IntegrationAction::LookupAddPaperOnline(state.add_draft.quick_input.clone())));
        }
    });
    let status = &state.integrations.enrich.add_lookup_status;
    if status.is_empty() {
        ui.text(palette.t("支持 DOI、arXiv 编号、PMID、ISBN 或论文标题；检索后可继续编辑。", "You can edit the fields after lookup.")).text_sm().muted();
    } else {
        ui.text(status).text_sm().muted();
    }
}

/// 绘制手工录入和在线补全共享的基本字段。
fn render_fields(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.text_input(&mut state.add_draft.title).placeholder(palette.t("标题（留空则沿用上方输入）", "Title (defaults to the lookup text)")).w_fill().small();
    ui.text_input(&mut state.add_draft.authors).placeholder(palette.t("作者（分号分隔，姓名可含逗号）", "Authors (separate with semicolons)")).w_fill().small();
    ui.row().w_fill().gap(6).children(|ui| {
        ui.text_input(&mut state.add_draft.year).placeholder(palette.t("年份", "Year")).w(90).small();
        ui.text_input(&mut state.add_draft.venue).placeholder(palette.t("期刊 / 会议", "Journal / conference")).w_fill().small();
        ui.text_input(&mut state.add_draft.doi).placeholder("DOI").w(150).small();
    });
    render_extended_fields(ui, &mut state.add_draft, palette);
    ui.textarea(&mut state.integrations.enrich.add_abstract)
        .placeholder(palette.t("摘要（在线检索补全后自动回填，也可手动输入）", "Abstract (filled by lookup or entered manually)")).w_fill().multiline(3);
}

/// 绘制出版信息、引用数与链接字段。
fn render_extended_fields(ui: &mut Ui<'_>, d: &mut crate::AddPaperDraft, palette: &UiPalette) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.text_input(&mut d.volume).placeholder(palette.t("卷", "Volume")).w_fill().small();
        ui.text_input(&mut d.issue).placeholder(palette.t("期", "Issue")).w_fill().small();
        ui.text_input(&mut d.pages).placeholder(palette.t("页码", "Pages")).w_fill().small();
        ui.text_input(&mut d.citations).placeholder(palette.t("被引次数", "Citations")).w_fill().small();
    });
    ui.row().w_fill().gap(6).children(|ui| {
        ui.text_input(&mut d.publisher).placeholder(palette.t("出版社", "Publisher")).w_fill().small();
        ui.text_input(&mut d.issn).placeholder("ISSN").w_fill().small();
        ui.text_input(&mut d.isbn).placeholder("ISBN").w_fill().small();
    });
    ui.text_input(&mut d.url).placeholder(palette.t("原文链接", "Article URL")).w_fill().small();
    ui.text_input(&mut d.oa_url).placeholder(palette.t("开放获取链接", "Open access URL")).w_fill().small();
    ui.text_input(&mut d.openalex_id).placeholder(palette.t("OpenAlex 标识", "OpenAlex ID")).w_fill().small();
}

/// 提交完整文献草稿或关闭弹窗。
fn render_actions(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
            ui.close_dialog("add-paper");
            state.add_dialog_open = false;
        }
        if ui.button(palette.t("添加到文献库", "Add to library")).icon(IconName::Plus).primary().small()
            .disabled(state.integrations.enrich.add_lookup_busy).clicked()
        {
            actions.push(UiAction::SubmitAddPaper(state.add_draft.clone()));
            ui.close_dialog("add-paper");
            state.add_dialog_open = false;
        }
    });
}
