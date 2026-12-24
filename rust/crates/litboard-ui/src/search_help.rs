//! 语法速查与可直接执行的常用和高级检索示例。
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::Ui;

const COMMON: &[(&str, &str, &str)] = &[
    ("锂电池 综述", "关键词均须命中，可分布在标题、作者、期刊、摘要、笔记、标签或引用键中", "Every keyword must match across title, author, venue, abstract, notes, tags, or citation key."),
    ("\"solid state\"", "引号内的词按完整短语匹配", "Quotes match an exact phrase."),
    ("tag:Rust", "按标签精确过滤", "Filter by exact tag."),
    ("year>=2024", "年份、被引次数和评分可用 =、>、>=、<、<=", "Use =, >, >=, <, or <= for year, citation count, and rating."),
    ("has:pdf", "具备 pdf / epub / snapshot / notes / doi / abstract / annotations / supp", "Require pdf, epub, snapshot, notes, doi, abstract, annotations, or supp."),
    ("missing:doi", "缺少指定字段或附件", "Find missing fields or attachments."),
    ("missing:abstract", "缺少摘要", "Find papers missing an abstract."),
    ("is:read", "阅读状态 unread / reading / read / trash", "Reading status: unread, reading, read, or trash."),
    ("status:reading", "筛选在读文献", "Find papers currently being read."),
    ("tag:电池 AND year>2022 NOT is:read", "大写 AND、OR、NOT 组合，相邻条件默认 AND", "Combine terms using uppercase AND, OR, and NOT. Adjacent terms imply AND."),
];
const ADVANCED: &[(&str, &str, &str)] = &[
    ("venue:\"Nature Energy\"", "字段 title / author / venue / tag / type / status / rating / year / citations / doi / key / notes / abstract / publisher / place / series / sourcetype", "Fields: title, author, venue, tag, type, status, rating, year, citations, doi, key, notes, abstract, publisher, place, series, sourcetype."),
    ("key:smith", "引用键子串匹配。完整键请用按 bibkey 检索", "Match part of a citation key. For an exact key, use Find by BibTeX key."),
    ("citations>50", "被引次数超过 50", "Find papers cited more than 50 times."),
    ("annotations>=2", "数量比较 annotations / notes / attachments / pdfs", "Compare counts for annotations, notes, attachments, or pdfs."),
    ("folder:\"课题 A\"", "文件夹名称或 folderid，含全部子目录", "Match a folder name or folderid, including all subfolders."),
    ("lastread>=2024-01-01", "最近阅读日期 YYYY[-MM[-DD]]，missing:lastread 表示未读过", "Last read date uses YYYY[-MM[-DD]]. missing:lastread finds unread papers."),
    ("ann(text:架构)", "匹配批注摘录", "Match highlighted annotation text."),
    ("ann(text:量子 color:#ffd400 page>=2)", "同一批注须满足组内条件，可用 text / comment / color / page / type / tag", "One annotation must match every term. Use text, comment, color, page, type, or tag."),
    ("note(title:方法 content:材料)", "同一笔记的 title / content / format", "Match title, content, or format in the same note."),
    ("att(kind:supp)", "附件字段 kind / name / path / zotero，也可用 attachment", "Attachment fields: kind, name, path, or zotero. You can also use attachment."),
    ("/perovskite.*stab/", "正则忽略大小写，按原始文字匹配", "Regular expressions match the original text and ignore case."),
    ("(tag:电池 OR tag:锂) !is:trash", "括号分组，! 或 - 前缀取反", "Use parentheses to group terms and ! or - to negate."),
];

/// 可滚动的两组示例与回退提示。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w(560).gap(8).children(|ui| {
        ui.text(palette.t("点击示例立即检索。语法有误时按普通子串搜索，修正后才能保存检索。", "Select an example to run it. Invalid syntax falls back to plain text search. Fix the syntax before saving the search.")).text_sm().muted();
        ui.scroll().w_fill().max_h(420).gap(5).children(|ui| {
            for (title, examples) in [(palette.t("常用", "Common examples"), COMMON), (palette.t("高级语法", "Advanced syntax"), ADVANCED)] {
                ui.text(title).font_semibold();
                for &(expr, zh, en) in examples {
                    ui.column().w_fill().px(8).py(5).gap(3).rounded(7).bg(palette.surface_2).children(|ui| {
                        if ui.button(expr).outline().small().clicked() {
                            actions.push(UiAction::SearchChanged(expr.into()));
                            state.reader_workbench.focus_search_requested = true;
                            state.search_help_open = false;
                        }
                        ui.text(palette.t(zh, en)).text_sm().muted();
                    });
                }
            }
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(palette.t("关闭", "Close")).primary().small().clicked() { state.search_help_open = false; }
        });
        if !state.search_help_open { ui.close_dialog("search-help"); }
    });
}
