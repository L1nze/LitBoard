//! 用合成阅读会话离屏验证双语操作、原文、动作身份与快捷键。

use cpui::{App, Context, Key, Offscreen, Ui, accesskit::Rect};
use litboard_app::AppState;
use litboard_ui::epub_reader::{EpubAction, EpubReaderViewState, EpubTocItemView};
use litboard_ui::{
    AgentAction, PaperAnnotationView, PaperNoteView, UiAction, UiLanguage, UiViewState,
    litboard_light_theme, render_workspace,
};

const EXCERPT: &str = "合成选区原文";
const COMMENT: &str = "自定义评论";
const PROVIDER: &str = "自定义服务商";
const MARKER: &str = r#"<!--lbex {"v":1,"paperId":"origin","annotationId":"ann","pageIndex":0} -->"#;
const WIDTH: f64 = 1280.;
const HEIGHT: f64 = 1000.;

struct Reader {
    state: UiViewState,
    actions: Vec<UiAction>,
}

impl App for Reader {
    /// 记录每次布局刷新时发出的动作。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.actions.extend(render_workspace(ui, &mut self.state));
    }
}

/// 构造含批注、旧摘录和自定义标签的 PDF 会话。
fn reader() -> Reader {
    let mut app = AppState::with_synthetic_count(1);
    let paper = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::OpenPaperReader(paper.clone()));
    let mut state = app.view;
    let tab = &mut state.reader_tabs[0];
    tab.annotations = vec![PaperAnnotationView {
        id: "ann".into(), kind: "highlight".into(), color_hex: 0xffd400,
        page_label: "第 1 页".into(), text: EXCERPT.into(), comment: COMMENT.into(),
    }];
    tab.excerpt_text = EXCERPT.into();
    tab.translator_provider_label = PROVIDER.into();
    tab.popover.open = true;
    tab.popover.anchor_vp = [30., 70.];
    (tab.viewport_w_px, tab.viewport_h_px) = (660, 820);
    state.annotation_pages.insert("ann".into(), 1);
    state.annotation_tags.insert("ann".into(), vec!["自定义标签".into()]);
    state.right_sidebar_width = 270.;
    let wb = &mut state.reader_workbench;
    let content = format!("{MARKER}\n笔记正文原文\n<!--/lbex-->");
    wb.reader_notes = vec![PaperNoteView {
        id: "note".into(), paper_id: paper.to_string(), title: "合成笔记标题".into(),
        content: content.clone(), legacy_html: true,
    }];
    wb.active_note_id = Some("note".into());
    wb.note_draft_content = content;
    wb.note_preview_mode = true;
    Reader { state, actions: Vec::new() }
}

/// 在同一会话中切换为合成电子书。
fn show_epub(reader: &mut Reader) {
    let tab = &mut reader.state.reader_tabs[0];
    tab.kind = "EPUB".into();
    let book = EpubReaderViewState {
        blocks: Vec::new(), tab_id: tab.id.clone(), paper_id: tab.paper_id.clone(),
        title: "合成书名".into(), chapter_index: 0, chapter_count: 2,
        chapter_title: "章节原名".into(), chapter_paragraphs: vec![EXCERPT.into()],
        toc_items: vec![EpubTocItemView { title: "目录原名".into(), chapter_index: 0 }],
        prefs: Default::default(), search_query: String::new(), search_matches: Vec::new(),
        match_index: 0, search_match_para: None, pending_scroll_para: None, visible_para: 0,
        reading_cfi: String::new(), pending_note_export: None, annotation_paragraphs: Default::default(),
        selected_para_idx: Some(0), selected_text: EXCERPT.into(), selected_cfi: "sample-cfi".into(),
        popover_open: true, popover_color_hex: 0xffd400, popover_comment: COMMENT.into(),
        annotations: Vec::new(), tts_playing: false, tts_paused: false, tts_sentence_index: 0,
        tts_sentence_total: 0, tts_current_sentence: String::new(),
    };
    reader.state.reader_workbench.epub_views.insert(tab.id.clone(), book);
}

/// 查找窗口内的可见文本或控件。
fn bounds(ctx: &Context, text: &str) -> Rect {
    ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        let rect = node.bounds()?;
        (node.label().or(node.value()) == Some(text)
            && rect.x1 > rect.x0 && rect.y1 > rect.y0
            && rect.x0 >= 0. && rect.x1 <= WIDTH && rect.y0 >= 0. && rect.y1 <= HEIGHT).then_some(rect)
    }).unwrap_or_else(|| panic!("missing visible control or text: {text}"))
}

/// 在控件中心模拟按下和释放。
fn click(ctx: &mut Context, output: &mut Offscreen, reader: &mut Reader, text: &str) {
    let rect = bounds(ctx, text);
    reader.actions.clear();
    ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.) as f32, ((rect.y0 + rect.y1) / 2.) as f32));
    (ctx.input.down, ctx.input.pressed) = (true, true);
    ctx.frame(output, reader);
    (ctx.input.down, ctx.input.pressed, ctx.input.released) = (false, false, true);
    ctx.frame(output, reader);
    ctx.input.released = false;
}

/// 切换语言并稳定离屏布局。
fn frame(ctx: &mut Context, output: &mut Offscreen, reader: &mut Reader, language: UiLanguage) {
    reader.state.language = language;
    for _ in 0..4 { ctx.frame(output, reader); }
    reader.actions.clear();
}

/// 核对常用 PDF 操作、注释正文与笔记导出。
fn pdf(ctx: &mut Context, output: &mut Offscreen, reader: &mut Reader) {
    frame(ctx, output, reader, UiLanguage::ZhCn);
    for label in ["下划线", "译为英文", "编辑评论", "导出所选笔记", "↩ 定位原文"] {
        bounds(ctx, label);
    }
    frame(ctx, output, reader, UiLanguage::EnUs);
    for label in ["Underline", "Translate to English", "Edit comment", "Export selected note",
        "Export marks to Word", "↩ Go to source", "Page 1 · Highlight", "Delete annotation (can be undone)", PROVIDER, COMMENT] {
        bounds(ctx, label);
    }
    bounds(ctx, "笔记正文原文");
    bounds(ctx, "#自定义标签 ×");
    assert!(reader.state.reader_workbench.note_draft_content.starts_with(MARKER));
    click(ctx, output, reader, "↩ Go to source");
    assert!(reader.actions.iter().any(|a| matches!(a, UiAction::Agent(AgentAction::JumpToExcerpt(s)) if s == MARKER)));
    reader.state.reader_workbench.note_preview_mode = false;
    frame(ctx, output, reader, UiLanguage::EnUs);
    bounds(ctx, "Save note");
    bounds(ctx, "Editing saves the note as Markdown and keeps the original HTML.");
    frame(ctx, output, reader, UiLanguage::ZhCn);
    ctx.input.push_key(Key::Escape);
    ctx.frame(output, reader);
    assert!(!reader.state.reader_tabs[0].popover.open);
}

/// 核对同会话的电子书选区、导出与翻章。
fn epub(ctx: &mut Context, output: &mut Offscreen, reader: &mut Reader) {
    show_epub(reader);
    frame(ctx, output, reader, UiLanguage::EnUs);
    for label in ["Contents", "Next chapter", "Add excerpt to note", "Export selected note", "章节原名"] {
        bounds(ctx, label);
    }
    click(ctx, output, reader, "Add excerpt to note");
    assert!(reader.actions.iter().any(|a| matches!(a, UiAction::Epub { tab_id, action: EpubAction::SelectionToNote }
        if tab_id == &reader.state.reader_tabs[0].id)));
    frame(ctx, output, reader, UiLanguage::ZhCn);
    for label in ["目录", "下章", "摘录入笔记", "导出所选笔记", "章节原名"] { bounds(ctx, label); }
    ctx.input.push_key(Key::PageDown);
    ctx.frame(output, reader);
    assert!(reader.actions.iter().any(|a| matches!(a, UiAction::Epub { action: EpubAction::NextChapter, .. })));
}

/// 验证中英界面切换、真实点击和原始内容。
#[test]
fn reader_controls_follow_language() {
    let mut reader = reader();
    let mut ctx = Context::new(litboard_light_theme());
    let mut output = Offscreen::new(WIDTH as f32, HEIGHT as f32, 1.).unwrap();
    pdf(&mut ctx, &mut output, &mut reader);
    epub(&mut ctx, &mut output, &mut reader);
}
