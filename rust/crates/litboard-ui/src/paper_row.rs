//! 文献表行投影结构与 `UiViewState` 便捷查询辅助方法。

use crate::state::{UiAction, UiViewState};
use crate::state_types::{EditPaperDraft, PaperAnnotationView, PaperAttachmentView, StatusFilter};
use crate::theme::UiPalette;
use cpui::IconName;
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 文献表行与详情面板共用的文献投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperRowView {
    /// 文献标识。
    pub id: PaperId,
    /// 引用键。
    pub citekey: String,
    /// 标题。
    pub title: String,
    /// 作者摘要串。
    pub authors: String,
    /// 出版年份。
    pub year: Option<i64>,
    /// 期刊或会议名。
    pub venue: String,
    /// 条目类型（`article` 等）。
    pub entry_type: String,
    /// 卷号。
    pub volume: String,
    /// 期号。
    pub issue: String,
    /// 页码范围。
    pub pages: String,
    /// 语种。
    pub language: String,
    /// 出版商。
    pub publisher: String,
    /// ISSN。
    pub issn: String,
    /// ISBN。
    pub isbn: String,
    /// 原文链接 URL。
    pub url: String,
    /// 期刊分区标签（如 `Q1` / `CCF-A`）。
    pub journal_rank: String,
    /// 阅读状态（`unread` / `reading`）。
    pub status: String,
    /// 评分（0–5）。
    pub rating: u8,
    /// DOI。
    pub doi: String,
    /// 摘要文本。
    pub abstract_text: String,
    /// 首条阅读笔记投影。
    pub notes: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 所属目录列表。
    pub folder_ids: Vec<String>,
    /// 是否有本地 PDF 附件。
    pub has_local_pdf: bool,
    /// 是否有在线原文链接。
    pub has_online_link: bool,
    /// 附件详情列表。
    pub attachments: Vec<PaperAttachmentView>,
    /// PDF/EPUB 批注列表。
    pub annotations: Vec<PaperAnnotationView>,
    /// 全文检索开启时本篇命中的 1 基页码列表（升序去重）。
    pub fulltext_hit_pages: Vec<usize>,
    /// 是否在回收站中。
    pub deleted: bool,
    /// 最近阅读时间戳。
    pub last_read_at: Option<i64>,
    /// 添加时间戳（毫秒，供扩展列显示）。
    pub added_at: i64,
    /// 修改时间戳（毫秒，供扩展列显示）。
    pub updated_at: i64,
}

impl UiViewState {
    /// 返回当前选中的文献投影。
    pub fn selected_paper(&self) -> Option<&PaperRowView> {
        self.selected_row.and_then(|idx| self.visible_papers.get(idx))
    }

    /// 返回当前是否存在任意激活的筛选条件。
    pub fn has_active_filters(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.status_filter != StatusFilter::All
            || self.selected_tag.is_some()
            || self.selected_year.is_some()
            || self.selected_folder.is_some()
            || self.fulltext_enabled
    }

    /// 将当前选中文献完整 16 字段填入行内编辑草稿并进入编辑态。
    pub fn begin_inline_edit(&mut self) {
        if let Some(p) = self.selected_paper().cloned() {
            let entry_type = if p.entry_type.trim().is_empty() { "article".into() } else { p.entry_type };
            self.edit_draft = EditPaperDraft {
                paper_id: Some(p.id),
                title: p.title,
                authors: p.authors,
                year: p.year.map(|y| y.to_string()).unwrap_or_default(),
                entry_type,
                venue: p.venue,
                volume: p.volume,
                issue: p.issue,
                pages: p.pages,
                language: p.language,
                publisher: p.publisher,
                issn: p.issn,
                isbn: p.isbn,
                doi: p.doi,
                url: p.url,
                citekey: p.citekey,
                abstract_text: p.abstract_text,
                tags: p.tags.join(", "),
                notes: p.notes,
                more_expanded: false,
            };
            self.detail_editing = true;
        }
    }
}

/// 虚拟化文献表展示行条目（文献主行或展开后的附件子行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableDisplayRow {
    /// 文献主行（指向 `visible_papers` 下标）。
    Paper(usize),
    /// 展开的附件子行（指向所属文献与附件下标）。
    Attachment {
        /// 文献行下标。
        paper_idx: usize,
        /// 附件下标。
        att_idx: usize,
    },
}

/// 零额外分配快路径的虚拟表展示模型（无展开行时为 O(1) 映射，保持 50k 帧率）。
#[derive(Debug, Clone)]
pub(crate) enum TableDisplayModel {
    /// 无任何展开行时的 O(1) 直通模式。
    Direct(usize),
    /// 存在展开附件子行时的扁平化索引列表。
    Expanded(Vec<TableDisplayRow>),
}

impl TableDisplayModel {
    /// 根据可见文献与展开集合构建虚拟表展示模型。
    pub(crate) fn build(papers: &[PaperRowView], expanded: &BTreeSet<PaperId>) -> Self {
        if expanded.is_empty() {
            return Self::Direct(papers.len());
        }
        let mut rows = Vec::with_capacity(papers.len() + expanded.len() * 2);
        for (paper_idx, p) in papers.iter().enumerate() {
            rows.push(TableDisplayRow::Paper(paper_idx));
            if expanded.contains(&p.id) {
                for att_idx in 0..p.attachments.len() {
                    rows.push(TableDisplayRow::Attachment { paper_idx, att_idx });
                }
            }
        }
        Self::Expanded(rows)
    }

    /// 返回虚拟表总展示行数。
    pub(crate) fn len(&self) -> usize {
        match self { Self::Direct(n) => *n, Self::Expanded(v) => v.len() }
    }

    /// 按显示行下标读取对应文献行或附件子行。
    pub(crate) fn get(&self, display_idx: usize) -> Option<TableDisplayRow> {
        match self {
            Self::Direct(n) => (display_idx < *n).then_some(TableDisplayRow::Paper(display_idx)),
            Self::Expanded(v) => v.get(display_idx).copied(),
        }
    }

    /// 将文献下标映射为虚拟表显示行下标。
    pub(crate) fn paper_to_display(&self, paper_idx: usize) -> Option<usize> {
        match self {
            Self::Direct(n) => (paper_idx < *n).then_some(paper_idx),
            Self::Expanded(v) => v.iter().position(|r| matches!(r, TableDisplayRow::Paper(i) if *i == paper_idx)),
        }
    }
}

/// 格式化全文命中页码胶囊文案（如 `全文 ×2（第 1,3 页）`）。
pub(crate) fn format_fulltext_badge(pages: &[usize]) -> String {
    let preview: Vec<String> = pages.iter().take(4).map(usize::to_string).collect();
    let suffix = if pages.len() > 4 { "…" } else { "" };
    format!("全文 ×{}（第 {}{} 页）", pages.len(), preview.join(","), suffix)
}

/// 将 Unix 毫秒时间戳格式化为简短 `YYYY-MM-DD` 日期串。
pub(crate) fn format_ts_date(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let days = (ms / 86_400_000) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if m <= 2 { y + 1 } else { y };
    format!("{yr:04}-{m:02}-{d:02}")
}

/// 处理虚拟表行选中与激活事件（主行切选/双击阅读，附件子行单击直开附件）。
pub(crate) fn handle_table_selection(
    state: &mut UiViewState, display: &TableDisplayModel, prev_disp: Option<usize>,
    display_sel: Option<usize>, activated: Option<usize>, actions: &mut Vec<UiAction>,
) {
    if display_sel != prev_disp && let Some(d_idx) = display_sel {
        match display.get(d_idx) {
            Some(TableDisplayRow::Paper(pi)) if state.selected_row != Some(pi) => {
                state.selected_row = Some(pi);
                state.detail_editing = false;
                actions.push(UiAction::SelectPaper(state.selected_paper().map(|p| p.id.clone())));
            }
            Some(TableDisplayRow::Attachment { paper_idx, att_idx }) => {
                state.selected_row = Some(paper_idx);
                push_open_attachment(state, paper_idx, att_idx, actions);
            }
            _ => {}
        }
    }
    if let Some(d_idx) = activated {
        match display.get(d_idx) {
            Some(TableDisplayRow::Paper(pi)) => if let Some(p) = state.visible_papers.get(pi) { actions.push(UiAction::OpenPaperReader(p.id.clone())); },
            Some(TableDisplayRow::Attachment { paper_idx, att_idx }) => push_open_attachment(state, paper_idx, att_idx, actions),
            None => {}
        }
    }
}

/// 根据文献与附件下标发出 `OpenAttachment` 动作。
fn push_open_attachment(state: &UiViewState, paper_idx: usize, att_idx: usize, actions: &mut Vec<UiAction>) {
    if let Some(p) = state.visible_papers.get(paper_idx) && let Some(att) = p.attachments.get(att_idx) {
        actions.push(UiAction::OpenAttachment { paper_id: p.id.clone(), attachment_id: att.id.clone() });
    }
}

/// 渲染展开后的单条附件虚拟子行（跨列排布类型图标、完整文件名、本地/云端与主附件徽标）。
pub(crate) fn render_attachment_subrow(
    row: &mut cpui::TableRow<'_, '_>, paper_id: &PaperId, att: &PaperAttachmentView,
    palette: &UiPalette, extra_cols: (bool, bool, bool, bool), actions: &mut Vec<UiAction>,
) {
    let (icon, kind_lbl) = match att.kind.as_str() {
        "pdf" => (IconName::FileText, "PDF"), "epub" => (IconName::FileOpen, "EPUB"),
        "snapshot" => (IconName::Globe, "快照"), _ => (IconName::Paperclip, "附件"),
    };
    let name = if att.file_name.trim().is_empty() { &att.path } else { &att.file_name };
    row.cell(|ui| {
        ui.row().w_fill().h(34).gap(2).items_center().children(|ui| {
            ui.row().w(20).h(34).children(|_| {});
            ui.row().w(16).h(34).center().children(|ui| { ui.text("↳").text_sm().muted(); });
            ui.row().w(18).h(34).center().children(|ui| { ui.icon(icon).size(13).text_color(palette.accent_text); });
        });
    });
    row.cell(|ui| {
        let (_, hit) = ui.row().w_fill().h(34).items_center().children_with_response(|ui| {
            ui.text(name).text_sm().w_fill().truncate();
        });
        if hit.clicked() { actions.push(UiAction::OpenAttachment { paper_id: paper_id.clone(), attachment_id: att.id.clone() }); }
    });
    row.cell(|ui| {
        let (bg, fg, lbl) = if att.is_local { (palette.green_soft, palette.green_text, "本地") } else { (palette.amber_soft, palette.amber_text, "云端") };
        ui.row().px(5).py(1).rounded(999).bg(bg).children(|ui| { ui.text(lbl).text_size(10).text_color(fg); });
    });
    row.cell(|ui| {
        ui.row().gap(4).items_center().children(|ui| {
            ui.row().px(5).py(1).rounded(4).bg(palette.surface_2).children(|ui| { ui.text(kind_lbl).text_size(10).muted(); });
            if att.is_primary {
                ui.row().px(5).py(1).rounded(999).bg(palette.accent_soft).children(|ui| { ui.text("主").text_size(10).text_color(palette.accent_text).font_semibold(); });
            }
        });
    });
    row.text("");
    row.text("点击打开").muted();
    for _ in 0..2 { row.text(""); }
    for show in [extra_cols.0, extra_cols.1, extra_cols.2, extra_cols.3] { if show { row.text(""); } }
}
