//! 条件构建器、分组输入及按需校验的表达式预览。
use crate::dialogs::sync_dialog_flag;
use crate::governance_types::{QueryCondRow, QueryField as Field, QueryJoin, build_query_expression};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 列出可检索字段。
fn fields(palette: &UiPalette) -> [(Field, &'static str); 18] {
    [
        (Field::Title, palette.t("标题", "Title")),
        (Field::Author, palette.t("作者", "Author")),
        (Field::Venue, palette.t("期刊/会议", "Venue")),
        (Field::Tag, palette.t("标签", "Tag")),
        (Field::Type, palette.t("类型", "Type")),
        (Field::Status, palette.t("状态", "Status")),
        (Field::Year, palette.t("年份", "Year")),
        (Field::Citations, palette.t("被引次数", "Citations")),
        (Field::Rating, palette.t("评分", "Rating")),
        (Field::Doi, "DOI"),
        (Field::Key, palette.t("引用键", "Citekey")),
        (Field::Notes, palette.t("笔记", "Notes")),
        (Field::Abstract, palette.t("摘要", "Abstract")),
        (Field::Folder, palette.t("文件夹", "Folder")),
        (Field::FolderId, palette.t("文件夹 ID", "Folder ID")),
        (Field::LastRead, palette.t("最近阅读", "Last read")),
        (Field::Annotations, palette.t("批注数", "Annotations")),
        (Field::Attachments, palette.t("附件数", "Files")),
    ]
}

/// 列出计数目标。
fn counts(palette: &UiPalette) -> [(Field, &'static str); 4] {
    [
        (Field::Annotations, palette.t("批注", "Annotations")),
        (Field::NoteCount, palette.t("笔记", "Notes")),
        (Field::Attachments, palette.t("附件", "Files")),
        (Field::Pdfs, "PDF"),
    ]
}

const FLAGS: &[&str] = &["pdf", "notes", "annotations", "epub", "snapshot", "doi", "abstract", "unread", "reading", "read"];

/// 列出查询类型。
fn kinds(palette: &UiPalette) -> [(Field, &'static str); 8] {
    [
        (Field::Title, palette.t("字段", "Field")),
        (Field::Flag, palette.t("具备", "Has")),
        (Field::Missing, palette.t("缺失字段", "Missing")),
        (Field::Text, palette.t("关键词", "Keywords")),
        (Field::Annotation, palette.t("批注组", "Annotation")),
        (Field::Note, palette.t("笔记组", "Note")),
        (Field::Attachment, palette.t("附件组", "File")),
        (Field::Annotations, palette.t("数量比较", "Count")),
    ]
}

/// 仅在条件改变后解析预览表达式。
#[derive(Default)]
struct Preview {
    text: String,
    error: Option<String>,
}

/// 展示构建器并提交合法条件。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("overlay-query-builder", |ui| {
        sync_dialog_flag(ui, "query-builder", state.gov.query_builder_open);
        ui.dialog("query-builder").title(palette.t("可视化查询构建器", "Query builder")).children(|ui| {
            ui.column().w(560).gap(10).children(|ui| {
                render_rows(ui, palette, &mut state.gov.query_rows);
                let text = build_query_expression(&state.gov.query_rows);
                let valid = render_preview(ui, palette, &text);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    let cancel = ui.button(palette.t("取消", "Cancel")).ghost().small().clicked();
                    let apply = ui.button(palette.t("应用到搜索框", "Apply to search")).icon(IconName::Search).primary().small().disabled(!valid).clicked();
                    if apply { actions.push(UiAction::SearchChanged(text)); }
                    if cancel || apply {
                        ui.close_dialog("query-builder");
                        state.gov.query_builder_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("query-builder") { state.gov.query_builder_open = false; }
    });
}

/// 复用同一表达式的校验结果。
fn render_preview(ui: &mut Ui<'_>, palette: &UiPalette, text: &str) -> bool {
    let error = ui.local_mut("query-preview", Preview::default, |cache| {
        if cache.text != text {
            cache.text = text.to_owned();
            cache.error = litboard_query::parse_query(text).err().map(|err| err.to_string());
        }
        cache.error.clone()
    });
    ui.column().w_fill().p(8).gap(3).rounded(7).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("实时表达式预览", "Query preview")).text_sm().muted();
        ui.text(if text.is_empty() { palette.t("（请填写至少一条条件）", "Enter at least one condition") } else { text }).text_sm().mono().truncate();
        if let Some(err) = &error { ui.text(format!("{}{err}", palette.t("语法错误：", "Syntax error: "))).text_sm().text_color(palette.amber_text); }
    });
    !text.is_empty() && error.is_none()
}

/// 增删条件并保持至少一行。
fn render_rows(ui: &mut Ui<'_>, palette: &UiPalette, rows: &mut Vec<QueryCondRow>) {
    if rows.is_empty() { rows.push(QueryCondRow::default()); }
    let mut remove = None;
    ui.scroll().w_fill().max_h(230).gap(6).children(|ui| {
        for (index, row) in rows.iter_mut().enumerate() {
            ui.key(index, |ui| {
                ui.row().w_fill().gap(5).items_center().children(|ui| {
                    render_row(ui, palette, row);
                    if ui.button(palette.t("删", "Delete")).icon(IconName::Close).icon_only().ghost().small().tooltip(palette.t("删除此条件", "Remove condition")).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
    });
    if let Some(index) = remove { rows.remove(index); }
    ui.row().w_fill().gap(6).children(|ui| {
        if ui.button(palette.t("添加条件", "Add condition")).icon(IconName::Plus).outline().small().clicked() { rows.push(QueryCondRow::default()); }
        if ui.button(palette.t("清空条件", "Clear conditions")).ghost().small().clicked() { *rows = vec![QueryCondRow::default()]; }
    });
}

/// 将文献字段或数量目标归入对应条件类型。
fn kind(field: Field) -> Field {
    match field {
        Field::NoteCount | Field::Pdfs | Field::Attachments | Field::Annotations => Field::Annotations,
        Field::Flag | Field::Missing | Field::Text | Field::Annotation | Field::Note | Field::Attachment => field,
        _ => Field::Title,
    }
}

/// 切换类型时重置不兼容的值和比较符。
fn render_row(ui: &mut Ui<'_>, palette: &UiPalette, row: &mut QueryCondRow) {
    let joins = [(QueryJoin::And, "AND"), (QueryJoin::Or, "OR"), (QueryJoin::Not, "NOT")];
    ui.select(&mut row.join, &joins).w(76).small();
    let mut category = kind(row.field);
    if ui.select(&mut category, &kinds(palette)).w(if palette.language == crate::UiLanguage::EnUs { 120 } else { 100 }).small().changed() {
        row.field = category;
        row.value.clear();
        row.op = if category.comparable() { ">=" } else { ":" }.into();
    }
    match category {
        Field::Title | Field::Annotations => {
            let fields = fields(palette);
            let counts = counts(palette);
            let options = if category == Field::Title { &fields[..] } else { &counts[..] };
            if ui.select(&mut row.field, options).w(108).small().changed() {
                row.op = if row.field.comparable() { ">=" } else { ":" }.into();
                row.value.clear();
            }
            field_value(ui, palette, row);
        }
        Field::Flag | Field::Missing => choose_target(ui, palette, row),
        _ => group_value(ui, palette, row),
    }
}

/// 枚举存在与缺失目标。
fn choose_target(ui: &mut Ui<'_>, palette: &UiPalette, row: &mut QueryCondRow) {
    let mut opts: Vec<_> = FLAGS.iter().map(|&flag| (flag.to_owned(), flag)).collect();
    if row.field == Field::Missing {
        opts.retain(|(_, label)| !matches!(*label, "unread" | "reading" | "read"));
        for (field, label) in fields(palette) {
            if !opts.iter().any(|(key, _)| key == field.name()) { opts.push((field.name().to_owned(), label)); }
        }
    }
    if !opts.iter().any(|(key, _)| key == &row.value) {
        row.value = if row.field == Field::Flag { "pdf" } else { "doi" }.into();
    }
    ui.select(&mut row.value, &opts).w_fill().small();
}

/// 提供与字段类型对应的比较及输入。
fn field_value(ui: &mut Ui<'_>, palette: &UiPalette, row: &mut QueryCondRow) {
    if row.field.comparable() {
        let ops = [">=", "<=", "=", ">", "<"].map(|op| (op.to_owned(), op));
        if !ops.iter().any(|(op, _)| op == &row.op) { row.op = ">=".into(); }
        ui.select(&mut row.op, &ops).w(68).small();
    }
    if row.field == Field::Status {
        let opts = [("reading".into(), palette.t("在读", "Reading")), ("unread".into(), palette.t("未读", "Unread")), ("read".into(), palette.t("已读", "Read")), ("trash".into(), palette.t("回收站", "Trash"))];
        if !opts.iter().any(|(key, _)| key == &row.value) { row.value = "reading".into(); }
        ui.select(&mut row.value, &opts).w_fill().small();
    } else {
        let hint = if row.field == Field::LastRead { "YYYY[-MM[-DD]]" } else if row.field.comparable() { palette.t("数字", "Number") } else { palette.t("匹配值", "Value") };
        ui.text_input(&mut row.value).placeholder(hint).w_fill().small();
    }
}

/// 支持同一对象内的组合条件。
fn group_value(ui: &mut Ui<'_>, palette: &UiPalette, row: &mut QueryCondRow) {
    let hint = match row.field {
        Field::Annotation => palette.t("如 text:量子 color:#ffd400 page>=2", "e.g. text:quantum color:#ffd400 page>=2"),
        Field::Note => palette.t("如 title:方法 content:材料 format:markdown", "e.g. title:methods content:data format:markdown"),
        Field::Attachment => palette.t("如 kind:supp name:\"data set\"", "e.g. kind:supp name:\"data set\""),
        _ => palette.t("关键词或短语", "Keyword or phrase"),
    };
    ui.text_input(&mut row.value).placeholder(hint).w_fill().small();
}
