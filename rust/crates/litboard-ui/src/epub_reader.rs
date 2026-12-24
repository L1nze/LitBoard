//! 独立 EPUB 专属阅读视图：字号排版、章节进度百分比、目录抽屉、主题切换、全书检索、CFI 划选批注浮条与朗读控制栏。

use crate::state_types::PaperAnnotationView;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};
use litboard_types::PaperId;
/// EPUB 划选批注 5 色预设（黄 / 绿 / 蓝 / 粉 / 紫）。
pub const EPUB_HIGHLIGHT_COLORS: [(u32, &str); 5] = [(0xffd400, "黄"), (0x34d399, "绿"), (0x60a5fa, "蓝"), (0xf472b6, "粉"), (0xa78bfa, "紫")];
/// EPUB 朗读可选语速档位（×10：0.8x / 1.0x / 1.2x / 1.5x / 2.0x）。
pub const EPUB_TTS_RATES_X10: [u8; 5] = [8, 10, 12, 15, 20];
/// EPUB 阅读纸面主题（原色 / 羊皮纸 / 夜间）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EpubTheme {
    #[doc = "原色白底。"] #[default] Original,
    #[doc = "护眼羊皮纸暖底。"] Sepia,
    #[doc = "夜间深色底。"] Night,
}

impl EpubTheme {
    /// 返回主题中文标签。
    pub const fn label(self) -> &'static str {
        match self { Self::Original => "原色", Self::Sepia => "羊皮纸", Self::Night => "夜间" }
    }

    /// 返回 `(纸面底色, 正文色, 辅助色, 卡片色)`。
    pub const fn colors(self) -> (Color, Color, Color, Color) {
        match self {
            Self::Original => (Color::hex(0xffffff), Color::hex(0x1f2430), Color::hex(0x64748b), Color::hex(0xf8fafc)),
            Self::Sepia => (Color::hex(0xf6eedb), Color::hex(0x3b2f1e), Color::hex(0x7c6a50), Color::hex(0xefe3c6)),
            Self::Night => (Color::hex(0x1e2028), Color::hex(0xe2e8f0), Color::hex(0x94a3b8), Color::hex(0x272a36)),
        }
    }
}
/// EPUB 阅读偏好设置（字号 `12..=24`、目录抽屉开关、主题与朗读语速）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubViewPrefs {
    #[doc = "正文字号像素（12–24）。"] pub font_size: u8,
    #[doc = "是否展开左侧目录抽屉。"] pub toc_open: bool,
    #[doc = "当前阅读主题。"] pub theme: EpubTheme,
    #[doc = "朗读语速倍率（×10，范围 8..=20）。"] pub tts_rate_x10: u8,
}

impl Default for EpubViewPrefs {
    fn default() -> Self { Self { font_size: 16, toc_open: true, theme: EpubTheme::Original, tts_rate_x10: 12 } }
}

impl EpubViewPrefs {
    /// 按给定字号钳制至 `12..=24` 并更新。
    pub fn set_font_size(&mut self, px: u8) { self.font_size = px.clamp(12, 24); }
    /// 按给定语速倍率（×10）钳制至 `8..=20` 并更新。
    pub fn set_tts_rate_x10(&mut self, rate_x10: u8) { self.tts_rate_x10 = rate_x10.clamp(8, 20); }
}

/// EPUB 目录抽屉条目投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubTocItemView {
    #[doc = "章节标题。"] pub title: String,
    #[doc = "0 基章节索引。"] pub chapter_index: usize,
}

/// EPUB 全书检索单条命中投影（支持跨章跳转）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubSearchHitView {
    #[doc = "0 基章节索引。"] pub chapter_index: usize,
    #[doc = "匹配词在章节纯文本中的字符偏移。"] pub char_offset: usize,
    #[doc = "上下文摘录片段。"] pub excerpt: String,
    #[doc = "对应 CFI 定位串。"] pub cfi: String,
}

/// 独立 EPUB 阅读器完整纯视图状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubReaderViewState {
    /// 当前章节富文本。
    pub blocks: Vec<litboard_reader_epub::blocks::Block>,
    #[doc = "标签唯一 ID。"] pub tab_id: String,
    #[doc = "所属文献 ID。"] pub paper_id: PaperId,
    #[doc = "电子书标题。"] pub title: String,
    #[doc = "当前 0 基章节索引。"] pub chapter_index: usize,
    #[doc = "总章节数。"] pub chapter_count: usize,
    #[doc = "当前章节标题。"] pub chapter_title: String,
    #[doc = "当前章节分段正文。"] pub chapter_paragraphs: Vec<String>,
    #[doc = "目录项列表。"] pub toc_items: Vec<EpubTocItemView>,
    #[doc = "排版与主题偏好。"] pub prefs: EpubViewPrefs,
    #[doc = "全书搜索关键词。"] pub search_query: String,
    #[doc = "全书命中列表。"] pub search_matches: Vec<EpubSearchHitView>,
    #[doc = "当前定位命中下标（0 基）。"] pub match_index: usize,
    #[doc = "当前定位命中对应的段落。"] pub search_match_para: Option<usize>,
    #[doc = "待滚动至指定段落。"] pub pending_scroll_para: Option<usize>,
    #[doc = "视口顶部实际可见段落。"] pub visible_para: usize,
    #[doc = "与文本选区分离的阅读锚点。"] pub reading_cfi: String,
    #[doc = "保存框开启时选中的笔记。"] pub pending_note_export: Option<String>,
    #[doc = "CFI 定位对应的章节、段落标记。"] pub annotation_paragraphs: std::collections::BTreeMap<usize, Vec<usize>>,
    #[doc = "当前选中的段落索引。"] pub selected_para_idx: Option<usize>,
    #[doc = "当前选中的段落文本。"] pub selected_text: String,
    #[doc = "当前选区的 CFI 锚点。"] pub selected_cfi: String,
    #[doc = "是否显示 CFI 划选批注浮条。"] pub popover_open: bool,
    #[doc = "浮条选中的批注色值。"] pub popover_color_hex: u32,
    #[doc = "浮条附带评论草稿。"] pub popover_comment: String,
    #[doc = "当前文献已持久化批注列表。"] pub annotations: Vec<PaperAnnotationView>,
    #[doc = "TTS 是否处于朗读会话中。"] pub tts_playing: bool,
    #[doc = "TTS 是否处于暂停态。"] pub tts_paused: bool,
    #[doc = "当前朗读句序号（0 基）。"] pub tts_sentence_index: usize,
    #[doc = "本章总句数。"] pub tts_sentence_total: usize,
    #[doc = "当前正在朗读的句子预览。"] pub tts_current_sentence: String,
}

/// EPUB 专属阅读器产出的意图动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpubAction {
    /// 块内字符选区。
    SelectRange(usize, usize, usize),
    #[doc = "上一章。"] PrevChapter,
    #[doc = "下一章。"] NextChapter,
    #[doc = "跳转到指定 0 基章节。"] JumpChapter(usize),
    #[doc = "设置正文字号（12–24）。"] SetFontSize(u8),
    #[doc = "切换左侧目录抽屉。"] ToggleToc,
    #[doc = "切换阅读主题。"] SetTheme(EpubTheme),
    #[doc = "执行全书检索。"] Search(String),
    #[doc = "跳至上一处检索命中。"] PrevMatch,
    #[doc = "跳至下一处检索命中。"] NextMatch,
    #[doc = "点击段落选中并计算 CFI。"] SelectParagraph { #[doc = "段落下标。"] para_idx: usize, #[doc = "段落原文。"] text: String },
    #[doc = "保存 CFI 批注（highlight / underline / note）。"] SaveAnnotation { #[doc = "类型。"] kind: String, #[doc = "色值。"] color_hex: u32, #[doc = "摘录。"] text: String, #[doc = "评论。"] comment: String, #[doc = "CFI。"] cfi: String },
    #[doc = "关闭 CFI 划选浮条。"] DismissPopover,
    #[doc = "开始或暂停/继续朗读。"] TtsPlayPause,
    #[doc = "停止朗读。"] TtsStop,
    #[doc = "切换朗读语速（×10）。"] TtsSetRateX10(u8),
    #[doc = "同步视口顶部可见段落。"] VisibleParagraph { #[doc = "章节序号。"] chapter: usize, #[doc = "段落序号。"] para: usize },
    #[doc = "从批注跳转原文。"] FocusAnnotation(String),
    #[doc = "追加所选批注至笔记。"] AnnotationsToNote(Vec<String>),
    #[doc = "汇总本附件批注为笔记。"] SummarizeAnnotations,
    #[doc = "追加当前选中文本至笔记。"] SelectionToNote,
    #[doc = "新建并选中当前文献笔记。"] CreateNote(String),
    #[doc = "打开选中笔记的 Word 保存框。"] RequestNoteExport(String),
    #[doc = "关闭 EPUB 标签页。"] CloseTab,
}

/// 生成章节进度文案（如 `第 2/8 章 · 25%`）。
pub fn chapter_progress_label(chapter_index: usize, chapter_count: usize) -> String {
    let total = chapter_count.max(1);
    let cur = (chapter_index + 1).min(total);
    let pct = (cur * 100) / total;
    format!("第 {cur}/{total} 章 · {pct}%")
}

/// 渲染独立电子书阅读视图。
pub fn render_epub_view(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette) -> Vec<EpubAction> {
    let mut actions = Vec::new();
    let typing = render_epub_body(ui, state, palette, &mut actions, true);
    layout::shortcuts(ui, state, typing, &mut actions);
    actions
}

/// 渲染正文并返回输入焦点。
fn render_epub_body(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>, focused: bool) -> bool {
    let mut typing = false;
    ui.column().fill().overflow_hidden().bg(palette.page_bg).children(|ui| {
        render_epub_topbar(ui, state, palette, actions);
        typing |= render_epub_search_bar(ui, state, palette, actions, focused);
        if state.tts_playing || state.tts_sentence_total > 0 { render_epub_tts_bar(ui, state, palette, actions); }
        if state.popover_open { typing |= popover::render(ui, state, palette, actions); }
        ui.row().fill().overflow_hidden().children(|ui| {
            if state.prefs.toc_open { render_epub_toc(ui, state, palette, actions); }
            rich::render_body(ui, state, palette, actions);
        });
    });
    typing
}

/// 渲染章节导航和排版工具。
fn render_epub_topbar(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().border;
    let progress = rich::progress(state.chapter_index, state.chapter_count, palette);
    ui.row().w_fill().px(10).py(7).gap(6).flex_wrap().items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        if ui.button(palette.t("目录", "Contents")).ghost().small().clicked() { actions.push(EpubAction::ToggleToc); }
        ui.text(&state.title).font_semibold().truncate();
        ui.badge(&progress).primary();
        ui.spacer();
        if ui.button("A-").outline().small().tooltip(palette.t("缩小字号", "Decrease font size")).disabled(state.prefs.font_size <= 12).clicked() { actions.push(EpubAction::SetFontSize(state.prefs.font_size.saturating_sub(2))); }
        ui.text(format_args!("{}px", state.prefs.font_size)).text_sm().muted();
        if ui.button("A+").outline().small().tooltip(palette.t("放大字号", "Increase font size")).disabled(state.prefs.font_size >= 24).clicked() { actions.push(EpubAction::SetFontSize(state.prefs.font_size + 2)); }
        for theme in [EpubTheme::Original, EpubTheme::Sepia, EpubTheme::Night] {
            let label = palette.t(theme.label(), match theme { EpubTheme::Original => "Original", EpubTheme::Sepia => "Sepia", EpubTheme::Night => "Night" });
            let btn = if state.prefs.theme == theme { ui.button(label).primary().small() } else { ui.button(label).ghost().small() };
            if btn.clicked() { actions.push(EpubAction::SetTheme(theme)); }
        }
        let tts_lbl = if state.tts_playing { palette.t("停止朗读", "Stop reading") } else { palette.t("朗读", "Read aloud") };
        if ui.button(tts_lbl).outline().small().clicked() { actions.push(if state.tts_playing { EpubAction::TtsStop } else { EpubAction::TtsPlayPause }); }
        if ui.button(palette.t("上章", "Previous chapter")).icon(IconName::ChevronLeft).icon_only().outline().small().tooltip(palette.t("上一章", "Previous chapter")).disabled(state.chapter_index == 0).clicked() { actions.push(EpubAction::PrevChapter); }
        if ui.button(palette.t("下章", "Next chapter")).icon(IconName::ChevronRight).icon_only().outline().small().tooltip(palette.t("下一章", "Next chapter")).disabled(state.chapter_index + 1 >= state.chapter_count.max(1)).clicked() { actions.push(EpubAction::NextChapter); }
        let close = palette.t("关闭电子书", "Close book");
        if ui.button(close).icon(IconName::Close).icon_only().ghost().small().tooltip(close).clicked() { actions.push(EpubAction::CloseTab); }
    });
}

/// 渲染全书检索。
fn render_epub_search_bar(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>, focused_pane: bool) -> bool {
    let border = ui.theme().border;
    let focus_search = focused_pane && ui.shortcut_pressed(cpui::Shortcut::command('f'));
    let mut focused = false;
    let total = state.search_matches.len();
    let count_lbl = if total == 0 { "0/0".into() } else { format!("{}/{total}", (state.match_index + 1).min(total)) };
    ui.row().w_fill().flex_wrap().px(10).py(5).gap(6).items_center().bg(palette.page_bg).border(1, border).children(|ui| {
        let resp = ui.text_input(&mut state.search_query).icon(IconName::Search).placeholder(palette.t("全书检索关键词…", "Find in book…")).w(220).small().response();
        if focus_search { ui.focus(&resp); }
        focused = focus_search || resp.focused() || resp.lost_focus();
        let search = ui.button(palette.t("搜索", "Search")).outline().small().clicked();
        if resp.submitted() || search {
            actions.push(EpubAction::Search(state.search_query.clone()));
        }
        ui.text(&count_lbl).text_sm().muted().tabular_nums(true);
        if ui.button(palette.t("上一处", "Previous")).ghost().small().disabled(total == 0).clicked() { actions.push(EpubAction::PrevMatch); }
        if ui.button(palette.t("下一处", "Next")).ghost().small().disabled(total == 0).clicked() { actions.push(EpubAction::NextMatch); }
        ui.spacer();
        if let Some(hit) = state.search_matches.get(state.match_index) {
            let short: String = hit.excerpt.chars().take(34).collect();
            let tail = if hit.excerpt.chars().count() > 34 { "…" } else { "" };
            ui.text(format_args!("{} {} · {short}{tail}", palette.t("章节", "Chapter"), hit.chapter_index + 1)).text_sm().muted().truncate();
        }
    });
    focused
}

/// 渲染朗读状态与语速。
fn render_epub_tts_bar(ui: &mut Ui<'_>, state: &EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().border;
    let cur = (state.tts_sentence_index + 1).min(state.tts_sentence_total.max(1));
    let status = if state.tts_paused { palette.t("已暂停", "Paused") } else { palette.t("朗读中", "Reading") };
    ui.row().w_fill().px(10).py(5).gap(6).items_center().bg(palette.accent_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(13).text_color(palette.accent_text);
        ui.text(format_args!("{status} · {cur}/{}", state.tts_sentence_total)).text_sm().font_semibold().text_color(palette.accent_text);
        ui.text(&state.tts_current_sentence).text_sm().muted().truncate();
        ui.spacer();
        for rate in EPUB_TTS_RATES_X10 {
            let lbl = format!("{:.1}x", f32::from(rate) / 10.0);
            let btn = if state.prefs.tts_rate_x10 == rate { ui.button(&lbl).primary().small() } else { ui.button(&lbl).ghost().small() };
            if btn.clicked() { actions.push(EpubAction::TtsSetRateX10(rate)); }
        }
        if ui.button(if state.tts_paused { palette.t("继续", "Resume") } else { palette.t("暂停", "Pause") }).outline().small().clicked() { actions.push(EpubAction::TtsPlayPause); }
        if ui.button(palette.t("停止", "Stop")).danger().small().clicked() { actions.push(EpubAction::TtsStop); }
    });
}

/// 渲染左侧可收起 EPUB 章节目录抽屉。
fn render_epub_toc(ui: &mut Ui<'_>, state: &EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().border;
    ui.column().w(220).h_fill().p(8).gap(4).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.text(format_args!("{} ({})", palette.t("目录", "Contents"), state.toc_items.len())).text_sm().font_semibold().muted();
        ui.scroll().fill().gap(2).children(|ui| {
            for item in &state.toc_items {
                let active = item.chapter_index == state.chapter_index;
                let bg = if active { palette.accent_soft } else { palette.surface_2 };
                let (_, row) = ui.row().w_fill().px(8).py(5).rounded(6).bg(bg).hover(|s| s.bg(palette.page_bg)).children_with_response(|ui| {
                    let lbl = ui.text(&item.title).text_sm().truncate();
                    if active { let _ = lbl.font_semibold().text_color(palette.accent_text); }
                });
                if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
                if row.clicked() { actions.push(EpubAction::JumpChapter(item.chapter_index)); }
            }
        });
    });
}

#[path = "epub_popover.rs"]
mod popover;

#[path = "epub_layout.rs"]
pub(crate) mod layout;
#[path = "epub_rich.rs"]
mod rich;
