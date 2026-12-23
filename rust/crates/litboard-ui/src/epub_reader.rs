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
    #[doc = "关闭 EPUB 标签页。"] CloseTab,
}

/// 生成章节进度文案（如 `第 2/8 章 · 25%`）。
pub fn chapter_progress_label(chapter_index: usize, chapter_count: usize) -> String {
    let total = chapter_count.max(1);
    let cur = (chapter_index + 1).min(total);
    let pct = (cur * 100) / total;
    format!("第 {cur}/{total} 章 · {pct}%")
}

/// 渲染完整独立 EPUB 阅读视图并收集本帧交互动作。
pub fn render_epub_view(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette) -> Vec<EpubAction> {
    let mut actions = Vec::new();
    ui.column().fill().bg(palette.page_bg).children(|ui| {
        render_epub_topbar(ui, state, palette, &mut actions);
        render_epub_search_bar(ui, state, palette, &mut actions);
        if state.tts_playing || state.tts_sentence_total > 0 {
            render_epub_tts_bar(ui, state, palette, &mut actions);
        }
        ui.row().fill().children(|ui| {
            if state.prefs.toc_open { render_epub_toc(ui, state, palette, &mut actions); }
            render_epub_body(ui, state, palette, &mut actions);
        });
    });
    actions
}

/// 渲染章节导航和排版工具。
fn render_epub_topbar(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().border;
    let progress = rich::progress(state.chapter_index, state.chapter_count, palette);
    ui.row().w_fill().px(10).py(7).gap(6).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        if ui.button(palette.t("目录", "Contents")).ghost().small().clicked() { actions.push(EpubAction::ToggleToc); }
        ui.text(&state.title).font_semibold().truncate();
        ui.badge(&progress).primary();
        ui.spacer();
        if ui.button("A-").outline().small().disabled(state.prefs.font_size <= 12).clicked() { actions.push(EpubAction::SetFontSize(state.prefs.font_size.saturating_sub(2))); }
        ui.text(format_args!("{}px", state.prefs.font_size)).text_sm().muted();
        if ui.button("A+").outline().small().disabled(state.prefs.font_size >= 24).clicked() { actions.push(EpubAction::SetFontSize(state.prefs.font_size + 2)); }
        for theme in [EpubTheme::Original, EpubTheme::Sepia, EpubTheme::Night] {
            let label = palette.t(theme.label(), match theme { EpubTheme::Original => "Original", EpubTheme::Sepia => "Sepia", EpubTheme::Night => "Night" });
            let btn = if state.prefs.theme == theme { ui.button(label).primary().small() } else { ui.button(label).ghost().small() };
            if btn.clicked() { actions.push(EpubAction::SetTheme(theme)); }
        }
        let tts_lbl = if state.tts_playing { palette.t("停止朗读", "Stop reading") } else { palette.t("朗读", "Read aloud") };
        if ui.button(tts_lbl).outline().small().clicked() { actions.push(if state.tts_playing { EpubAction::TtsStop } else { EpubAction::TtsPlayPause }); }
        if ui.button(palette.t("上章", "Previous")).icon(IconName::ChevronLeft).icon_only().outline().small().tooltip(palette.t("上一章", "Previous chapter")).disabled(state.chapter_index == 0).clicked() { actions.push(EpubAction::PrevChapter); }
        if ui.button(palette.t("下章", "Next")).icon(IconName::ChevronRight).icon_only().outline().small().tooltip(palette.t("下一章", "Next chapter")).disabled(state.chapter_index + 1 >= state.chapter_count.max(1)).clicked() { actions.push(EpubAction::NextChapter); }
    });
}

/// 渲染全书检索。
fn render_epub_search_bar(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().border;
    let total = state.search_matches.len();
    let count_lbl = if total == 0 { "0/0".into() } else { format!("{}/{total}", (state.match_index + 1).min(total)) };
    ui.row().w_fill().px(10).py(5).gap(6).items_center().bg(palette.page_bg).border(1, border).children(|ui| {
        let resp = ui.text_input(&mut state.search_query).icon(IconName::Search).placeholder(palette.t("全书检索关键词…", "Find in book…")).w(220).small().response();
        if resp.submitted() || ui.button(palette.t("搜索", "Search")).outline().small().clicked() {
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

/// 渲染 EPUB 章节正文流与内联 CFI 划选批注浮条。
fn render_epub_body(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let (paper_bg, fg, muted, card_bg) = state.prefs.theme.colors();
    let font_px = i32::from(state.prefs.font_size);
    ui.scroll().fill().p(20).gap(12).bg(paper_bg).children(|ui| {
        ui.text(&state.chapter_title).text_size(font_px + 4).font_bold().text_color(fg);
        if state.popover_open { render_cfi_popover(ui, state, palette, card_bg, actions); }
        for (idx, para) in state.chapter_paragraphs.iter().enumerate() {
            let selected = state.selected_para_idx == Some(idx);
            let annotated = state.annotations.iter().any(|a| !a.text.is_empty() && para.contains(&a.text));
            let bg = if selected { palette.accent_soft } else if annotated { palette.amber_soft } else { paper_bg };
            let (_, resp) = ui.column().w_fill().p(8).rounded(6).bg(bg).hover(|s| s.bg(card_bg)).children_with_response(|ui| {
                if let Some(block) = state.blocks.get(idx) { rich::render(ui, block, font_px, fg, palette); }
                else { ui.text(para).text_size(font_px).text_color(fg); }
                if selected { rich::sentences(ui, idx, para, palette, actions); }
                if annotated { ui.text(palette.t("已含批注", "Annotated")).text_sm().text_color(muted); }
            });
            if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if resp.clicked() && !selected && !para.is_empty() { actions.push(EpubAction::SelectParagraph { para_idx: idx, text: para.clone() }); }
        }
    });
}

/// 显示选区批注控件。
fn render_cfi_popover(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, card_bg: Color, actions: &mut Vec<EpubAction>) {
    let border = ui.theme().accent;
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(card_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Highlight).size(13).text_color(palette.accent_text);
            ui.text(palette.t("CFI 选区批注", "Annotate selection")).text_sm().font_semibold().text_color(palette.accent_text);
            ui.text(&state.selected_cfi).text_sm().mono().muted().truncate();
            ui.spacer();
            if ui.button(palette.t("关闭", "Close")).icon(IconName::Close).icon_only().ghost().small().tooltip(palette.t("关闭批注浮条", "Close annotation")).clicked() { actions.push(EpubAction::DismissPopover); }
        });
        ui.text(&state.selected_text).text_sm().truncate();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            for ((hex, name), en) in EPUB_HIGHLIGHT_COLORS.into_iter().zip(["Yellow","Green","Blue","Pink","Purple"]) {
                let name = palette.t(name, en);
                let active = state.popover_color_hex == hex;
                let btn = if active { ui.button(name).primary().small() } else { ui.button(name).outline().small() };
                if btn.clicked() { state.popover_color_hex = hex; }
            }
            ui.text_input(&mut state.popover_comment).placeholder(palette.t("可选批注评论…", "Optional comment…")).w_fill().small();
        });
        render_popover_save_buttons(ui, state, palette, actions);
    });
}

/// 保存选区批注。
fn render_popover_save_buttons(ui: &mut Ui<'_>, state: &EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    ui.row().w_fill().gap(6).children(|ui| {
        for (kind, label) in [("highlight", palette.t("高亮", "Highlight")), ("underline", palette.t("下划线", "Underline")), ("note", palette.t("笔记", "Note"))] {
            let btn = if kind == "highlight" { ui.button(label).primary().small() } else { ui.button(label).outline().small() };
            if btn.clicked() {
                actions.push(EpubAction::SaveAnnotation {
                    kind: kind.into(), color_hex: state.popover_color_hex, text: state.selected_text.clone(),
                    comment: state.popover_comment.clone(), cfi: state.selected_cfi.clone(),
                });
            }
        }
    });
}

#[path = "epub_rich.rs"]
mod rich;
