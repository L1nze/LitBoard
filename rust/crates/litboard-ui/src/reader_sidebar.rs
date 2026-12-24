//! 独立可复用 PDF 左侧导航栏（页面缩略图网格 + 缩进可点击大纲）与增强文内查找栏（`Aa`/`W`/上下命中）。

use crate::reader_types::ReaderAction;
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Bitmap, IconName, Ui};

/// 阅读器左侧导航栏分页模式（页面缩略图 / 文档大纲）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderSidebarTab {
    /// 页面缩略图网格视图。
    #[default]
    Thumbs,
    /// 结构化文档章节大纲视图。
    Outline,
}

impl ReaderSidebarTab {
    /// 返回分段控件索引。
    pub const fn as_index(self) -> usize {
        match self { Self::Thumbs => 0, Self::Outline => 1 }
    }

    /// 从分段控件索引恢复分页枚举。
    pub const fn from_index(idx: usize) -> Self {
        match idx { 1 => Self::Outline, _ => Self::Thumbs }
    }
}

/// 扁平结构化大纲节点视图（支持按层级缩进渲染与点击跳页）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNodeView {
    /// 章节标题文本。
    pub title: String,
    /// 目标 0 基页码索引（无跳转目标时为 `None`）。
    pub page_index: Option<usize>,
    /// 缩进层级深度（0 基）。
    pub depth: usize,
}

/// 单页缩略图展示数据（带可选预渲染位图）。
#[derive(Debug, Clone)]
pub struct PageThumbView {
    /// 0 基页码索引。
    pub page_index: usize,
    /// 可选低分辨率缩略图位图。
    pub bitmap: Option<Bitmap>,
}

/// 增强型 PDF 文内查找栏状态（区分大小写 `Aa`、全字匹配 `W` 与命中游标导航）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReaderFindState {
    /// 当前查找关键词。
    pub query: String,
    /// 是否区分大小写（`Aa`）。
    pub case_sensitive: bool,
    /// 是否仅匹配完整单词（`W`）。
    pub whole_word: bool,
    /// 当前高亮命中的 0 基下标。
    pub active_hit_idx: usize,
    /// 当前匹配总命中数。
    pub total_hits: usize,
}

impl ReaderFindState {
    /// 跳转到上一条命中（支持循环回绕）。
    pub fn step_prev(&mut self) {
        if self.total_hits == 0 { return; }
        self.active_hit_idx = if self.active_hit_idx == 0 { self.total_hits - 1 } else { self.active_hit_idx - 1 };
    }

    /// 跳转到下一条命中（支持循环回绕）。
    pub fn step_next(&mut self) {
        if self.total_hits == 0 { return; }
        self.active_hit_idx = (self.active_hit_idx + 1) % self.total_hits;
    }

    /// 格式化匹配计数徽标文本（如 `"3/12 匹配"` 或 `"0 匹配"`）。
    pub fn counter_label(&self) -> String {
        if self.total_hits == 0 {
            "0 匹配".into()
        } else {
            let cur = (self.active_hit_idx.min(self.total_hits - 1)) + 1;
            format!("{cur}/{} 匹配", self.total_hits)
        }
    }
}

/// 切换页面与大纲侧栏。
#[allow(clippy::too_many_arguments)]
pub fn render_reader_left_sidebar(
    ui: &mut Ui<'_>,
    tab_id: &str,
    active_tab: &mut ReaderSidebarTab,
    current_page_index: usize,
    thumbs: &[PageThumbView],
    outline: &[OutlineNodeView],
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().fill().p(10).gap(8).rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).children(|ui| {
        let mut idx = active_tab.as_index();
        if ui.segmented(&mut idx).small().w_fill().children(|g| { g.item(0, palette.t("页面", "Pages")); g.item(1, palette.t("大纲", "Outline")); }) {
            *active_tab = ReaderSidebarTab::from_index(idx);
        }
        ui.scroll().fill().gap(6).children(|ui| match *active_tab {
            ReaderSidebarTab::Thumbs => render_thumbs_grid(ui, tab_id, current_page_index, thumbs, palette, actions),
            ReaderSidebarTab::Outline => render_outline_tree(ui, tab_id, current_page_index, outline, palette, actions),
        });
    });
}

/// 渲染两列页面缩略图。
fn render_thumbs_grid(
    ui: &mut Ui<'_>, tab_id: &str, current_page: usize,
    thumbs: &[PageThumbView], palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if thumbs.is_empty() {
        ui.text(palette.t("暂无页面缩略图", "No page thumbnails")).text_sm().muted();
        return;
    }
    let columns = if ui.available_width() >= 180.0 { 2 } else { 1 };
    let previous = ui.local("thumbnail-current", || None::<usize>);
    let reveal = previous != Some(current_page);
    if reveal { ui.local_mut("thumbnail-current", || None, |stored| *stored = Some(current_page)); }
    for pair in thumbs.chunks(columns) {
        ui.row().w_fill().gap(6).children(|ui| {
            for item in pair {
                render_thumb_card(ui, tab_id, (current_page, reveal), item, palette, actions);
            }
        });
    }
}

/// 渲染单张缩略图。
fn render_thumb_card(
    ui: &mut Ui<'_>, tab_id: &str, (current_page, reveal): (usize, bool),
    item: &PageThumbView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let active = item.page_index == current_page;
    let border = if active { palette.accent_text } else { palette.glass_rim };
    let bg = if active { palette.accent_soft } else { palette.card_bg };
    let label = if active { palette.accent_text } else { palette.text_secondary };
    let (_, resp) = ui.column().w(84).p(5).gap(4).center().rounded(8).bg(bg).border(1, border).children_with_response(|ui| {
        if let Some(bmp) = &item.bitmap {
            let (bw, bh) = bmp.size();
            let h = (72.0 * (bh.max(1) as f32) / (bw.max(1) as f32)).clamp(64.0, 112.0);
            ui.image(bmp).size(72.0, h);
        } else {
            ui.column().size(72, 92).center().rounded(4).bg(palette.surface_2).children(|ui| {
                ui.icon(IconName::FileText).size(18).text_color(palette.text_secondary);
            });
        }
        ui.text(format_args!("{} {}", palette.t("页码", "Page"), item.page_index + 1))
            .text_size(11).text_color(label).tabular_nums(true);
    });
    if active && reveal { ui.scroll_into_view(&resp); }
    if resp.clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.to_owned(), page_1based: item.page_index + 1 }));
    }
}

/// 渲染可点击跳页的缩进大纲。
fn render_outline_tree(
    ui: &mut Ui<'_>, tab_id: &str, current_page: usize,
    outline: &[OutlineNodeView], palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if outline.is_empty() {
        ui.text(palette.t("未检测到章节目录", "No outline found")).text_sm().muted();
        return;
    }
    for node in outline {
        let indent = (node.depth.min(6) as f32) * 12.0;
        let active = node.page_index == Some(current_page);
        let bg = if active { palette.accent_soft } else { palette.glass_sidebar };
        let hover_bg = if active { bg } else { palette.surface_2 };
        let label = if active { palette.accent_text } else { ui.theme().foreground };
        let (_, resp) = ui.row().w_fill().pl(6.0 + indent).pr(6.0).py(4.0).gap(4).items_center().rounded(6).bg(bg)
            .hover(|s| s.bg(hover_bg)).children_with_response(|ui| {
                ui.text(&node.title).text_sm().text_color(label).truncate();
                ui.spacer();
                if let Some(p) = node.page_index {
                    ui.text(format_args!("{}", p + 1)).text_size(11).muted().tabular_nums(true);
                }
            });
        if resp.clicked() && let Some(p) = node.page_index {
            actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.to_owned(), page_1based: p + 1 }));
        }
    }
}

/// 查找选项变化时触发重新检索。
pub fn render_reader_find_bar(
    ui: &mut Ui<'_>, tab_id: &str, find: &mut ReaderFindState,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) -> bool {
    render_find_controls(ui, tab_id, find, palette, actions).0
}

/// 返回查询变化及输入焦点。
fn render_find_controls(ui: &mut Ui<'_>, tab_id: &str, find: &mut ReaderFindState, palette: &UiPalette, actions: &mut Vec<UiAction>) -> (bool, bool) {
    let (prev_q, prev_case, prev_word) = (find.query.clone(), find.case_sensitive, find.whole_word);
    let border = ui.theme().border;
    let focused = ui.row().flex_wrap().px(8).py(4).gap(4).items_center().rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        let input = ui.text_input(&mut find.query).icon(IconName::Search).placeholder(palette.t("文内查找…", "Find in document…")).w(140).small().response();
        let aa_btn = if find.case_sensitive { ui.button("Aa").primary().small() } else { ui.button("Aa").ghost().small() };
        if aa_btn.tooltip(palette.t("区分大小写", "Match case")).clicked() { find.case_sensitive = !find.case_sensitive; }
        let w_btn = if find.whole_word { ui.button("W").primary().small() } else { ui.button("W").ghost().small() };
        if w_btn.tooltip(palette.t("全字匹配", "Whole words")).clicked() { find.whole_word = !find.whole_word; }
        ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text(find.counter_label().replace("匹配", palette.t("匹配", "matches"))).text_size(11).text_color(palette.accent_text).tabular_nums(true);
        });
        for (label, tip, forward) in [("↑", palette.t("上一处匹配", "Previous match"), false), ("↓", palette.t("下一处匹配", "Next match"), true)] {
            if ui.button(label).ghost().small().disabled(find.total_hits == 0).tooltip(tip).clicked() {
                actions.push(UiAction::Reader(ReaderAction::StepFind { tab_id: tab_id.to_owned(), forward }));
            }
        }
        input.focused() || input.lost_focus()
    });
    let changed = find.query != prev_q || find.case_sensitive != prev_case || find.whole_word != prev_word;
    if changed {
        find.active_hit_idx = 0;
        actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id: tab_id.to_owned(), query: find.query.clone() }));
    }
    (changed, focused)
}

/// 仅在阅读后台任务运行时请求刷新。
pub(crate) fn reader_jobs_running(state: &crate::UiViewState) -> bool {
    state.reader_tabs.iter().any(|t| t.ocr_running || t.embedded_annotation_scanning)
        || state.reader_workbench.epub_views.values().any(|v| v.tts_playing && !v.tts_paused)
}

/// 使用当前标签独立的查找状态。
pub(crate) fn render_reader_find_strip(ui: &mut Ui<'_>, state: &mut crate::UiViewState, tab: &mut crate::ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>, open_now: bool, focused_pane: bool) {
    let mut find = tab.find.clone();
    if !open_now && tab.search_query.is_empty() { return; }
    find.query = tab.search_query.clone();
    let (changed, focused) = render_find_controls(ui, &tab.id, &mut find, palette, actions);
    if focused_pane { state.reader_workbench.find_state = find.clone(); }
    tab.pdf_input_focused |= focused;
    if changed {
        tab.search_query = find.query.clone();
        tab.find = find;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_state_counter_and_wraparound_navigation_work() {
        let mut st = ReaderFindState { query: "Rust".into(), case_sensitive: true, whole_word: false, active_hit_idx: 2, total_hits: 12 };
        assert_eq!(st.counter_label(), "3/12 匹配");
        st.step_next();
        assert_eq!(st.counter_label(), "4/12 匹配");
        st.active_hit_idx = 11;
        st.step_next();
        assert_eq!(st.active_hit_idx, 0);
        st.step_prev();
        assert_eq!(st.active_hit_idx, 11);
        assert_eq!(ReaderFindState::default().counter_label(), "0 匹配");
    }
}
