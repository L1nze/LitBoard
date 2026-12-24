//! 使用隔离 SQLite、内存 EPUB 和离屏窗口验证主要交互。
#![forbid(unsafe_code)]
use cpui::{App, Context, Offscreen, Ui, Key, Shortcut};
use litboard_app::{AppState, epub_ops::{build_epub_view_state, epub_select_range}};
use litboard_reader_epub::{EpubDocument, SampleEpubChapter, build_sample_epub, blocks::Block};
use litboard_research::ResearchWork;
use litboard_ui::{AgentApprovalView, AgentMessageView, RightPanelTab, UiAction, UiLanguage, UiPalette,
    UiViewState, epub_reader::{EpubReaderViewState, render_epub_view}, install_translations,
    litboard_light_theme, render_workspace, research_view::Action};

struct Screen {
    view: UiViewState,
    epub: Option<EpubReaderViewState>,
    actions: Vec<UiAction>,
}

impl App for Screen {
    /// 驱动真实工作区或电子书页面。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(book) = &mut self.epub {
            render_epub_view(ui, book, &UiPalette { language: self.view.language, ..UiPalette::for_preset(self.view.theme_preset) });
        } else {
            self.actions.extend(render_workspace(ui, &mut self.view));
        }
    }
}

/// 创建离屏画布并导出稳定帧。
fn snapshot(app: &mut Screen, name: &str) -> (Context, Offscreen) {
    install_translations();
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(1360., 860., 1.).unwrap();
    for _ in 0..3 { ctx.frame(&mut target, app); }
    let snap = target.snapshot();
    let dir = std::env::temp_dir().join("litboard-parity-screens");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
    let mut enc = png::Encoder::new(file, snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, 255]
    }).collect();
    enc.write_header().unwrap().write_image_data(&pixels).unwrap();
    (ctx, target)
}

/// 本地检索、收藏去重、引文网络和语言重启。
#[test]
fn discovery_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let open = || AppState::open_library(&dir.path().join("config"), &dir.path().join("library")).unwrap();
    let mut app = open();
    let work = ResearchWork { id: "W123456".into(), title: "Network effects in academic discovery".into(),
        year: Some(2024), cited_by: 136, source_name: "Research Policy".into(),
        abstract_text: "We study how citation networks influence discovery across disciplines.".into(),
        ..Default::default() };
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(&[work])).unwrap();
    let v = &mut app.view.integrations.discovery;
    v.open = true;
    v.source = "local".into();
    v.query = "Network".into();
    v.abstracts = true;
    app.dispatch(UiAction::Discovery(Action::Search));
    assert_eq!(app.view.integrations.discovery.rows.len(), 1);
    snapshot(&mut Screen { view: app.view.clone(), epub: None, actions: vec![] }, "discovery");
    snapshot_discovery_en(&app);
    for _ in 0..2 { app.dispatch(UiAction::Discovery(Action::ImportToLibrary(0))); }
    app.dispatch(UiAction::Discovery(Action::OpenCitationGraph(0)));
    assert!(app.view.graph_view.open);
    app.dispatch(UiAction::SetLanguage(UiLanguage::EnUs));
    drop(app);
    let mut app = open();
    assert_eq!(app.view.language, UiLanguage::EnUs);
    assert_eq!(app.view.visible_papers.len(), 1);
    snapshot(&mut Screen { view: app.view.clone(), epub: None, actions: vec![] }, "english");
    app.dispatch(UiAction::SetLanguage(UiLanguage::ZhCn));
    assert_eq!(app.view.settings.language_id, "zh-CN");
}

/// 构造含段落、列表和表格的电子书。
#[test]
fn epub_range() {
    let html = "<h2>Methods</h2><p><strong>Evidence</strong> matters. Read closely.</p>\
        <blockquote>Follow the evidence.</blockquote><ul><li>Read the paper</li></ul>\
        <table><tr><th>Group</th><th>Count</th></tr><tr><td>A</td><td>32</td></tr></table><img src='chart.png' alt='Figure 1 · Annual citations'/>";
    let bytes = build_sample_epub("Field guide", &[SampleEpubChapter::new("intro","Field guide",html,"")]);
    let doc = EpubDocument::open(&with_chart(bytes)).unwrap();
    let paper = serde_json::from_str(r#"{"id":"epub_test"}"#).unwrap();
    let mut book = build_epub_view_state(&doc, &paper, "epub-test");
    assert!(book.blocks.iter().any(|b| matches!(b,Block::Image { width: 320, height: 96, .. })));
    assert!(book.blocks.iter().any(|b| matches!(b,Block::Table(rows) if rows.len()==2)));
    let index = book.blocks.iter().position(|b| matches!(b,Block::Paragraph(s) if s.iter().any(|v| v.bold))).unwrap();
    epub_select_range(&doc, &mut book, index, 18, 31);
    assert_eq!(book.selected_text, "Read closely.");
    assert!(book.selected_cfi.starts_with("epubcfi("));
    book.popover_open = false;
    let mut screen = Screen { view: AppState::with_synthetic_count(1).view, epub: Some(book), actions: vec![] };
    snapshot(&mut screen, "epub");
    screen.view.language = UiLanguage::EnUs;
    snapshot(&mut screen, "epub-en");
}

/// 免费服务故障切换且付费服务不自动转发。
#[test]
fn translation_chain() {
    use litboard_integrations::translation::with_fallback;
    for error in ["EOF", "HTTP 429", "TLS timeout"] {
        let (text, id) = with_fallback("google", true, |id| if id == "google" { Err(error.into()) } else { Ok("译文") }).unwrap();
        assert_eq!((text, id.as_str()), ("译文","mymemory"));
    }
    let mut calls = 0;
    let result = with_fallback::<()>("openai", false, |_| { calls += 1; Err("EOF".into()) });
    assert!(result.is_err());
    assert_eq!(calls, 1);
    let mut seen = std::collections::BTreeSet::new();
    let errors = with_fallback::<()>("google", true, |id| {
        assert!(seen.insert(id.to_owned()));
        Err(format!("TLS timeout {id}"))
    }).unwrap_err();
    assert_eq!(seen.len(), 5);
    for id in seen { assert!(errors.contains(&format!("TLS timeout {id}"))); }
}

/// 点击离屏控件。
fn click(app: &mut Screen, ctx: &mut Context, target: &mut Offscreen, rect: cpui::accesskit::Rect) {
    ctx.input.pointer = Some(((rect.x0 + 12.) as f32, (rect.y0 + 10.) as f32));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
}

/// 验证矩阵、代码复制、审批预览与发送。
#[test]
fn composer_and_math() {
    let mut view = AppState::with_synthetic_count(4).view;
    view.right_panel = RightPanelTab::AiAssistant;
    view.right_sidebar_collapsed = false;
    view.right_sidebar_width = 465.;
    view.agent.active_session_id = Some("demo".into());
    view.agent.api_key_configured = true;
    view.agent.messages.push(AgentMessageView { role: "assistant".into(), reasoning: None, tool_calls: vec![],
        content: "## Citation matrix\n\\begin{pmatrix}\n1 & 2 \\\\\n3 & 4\n\\end{pmatrix}\n```rust\nlet n = 4;\r\n    // 中文🧪  \r\n```".into() });
    let mut app = Screen { view, epub: None, actions: vec![] };
    let (mut ctx, mut target) = snapshot(&mut app,"markdown");
    let bounds = ctx.accessibility().nodes.iter().find(|(_,n)| n.label()==Some("复制代码")).unwrap().1.bounds().unwrap();
    click(&mut app, &mut ctx, &mut target, bounds);
    assert!(app.actions.iter().any(|a| matches!(a,UiAction::CopyCitation(s) if s=="let n = 4;\r\n    // 中文🧪  ")));
    keyboard(&mut app,&mut ctx,&mut target);
    app.view.agent.pending_approval = Some(AgentApprovalView { id: "1".into(), tool: "edit_file".into(),
        summary: "research.md".into(), diff: vec!["- Preliminary results".into(), "+ Reviewed results".into()] });
    snapshot(&mut app,"approval");
}

/// 验证换行和普通回车提交。
fn keyboard(app: &mut Screen, ctx: &mut Context, target: &mut Offscreen) {
    let input = ctx.accessibility().nodes.iter().find(|(_,n)| n.role()==cpui::accesskit::Role::MultilineTextInput)
        .unwrap().1.bounds().unwrap();
    app.view.agent.draft_input = "test".into();
    click(app,ctx,target,input);
    ctx.input.shift = true;
    ctx.input.push_shortcut(Shortcut::new(Key::Enter).shift());
    ctx.frame(target,app);
    assert!(app.view.agent.draft_input.contains('\n'));
    ctx.input.shift = false;
    ctx.input.push_shortcut(Shortcut::new(Key::Enter));
    ctx.frame(target,app);
    assert!(app.actions.iter().any(|a| matches!(a,UiAction::SendAgentPrompt(_))));
    assert!(app.view.agent.draft_input.is_empty());
    app.view.agent.draft_input = "多字节 🧪".into();
    ctx.input.push_shortcut(Shortcut::command(Key::Enter));
    ctx.frame(target,app);
    assert!(app.actions.iter().any(|a| matches!(a,UiAction::SendAgentPrompt(s) if s == "多字节 🧪")));
    assert!(app.view.agent.draft_input.is_empty());
}

/// 模拟四渠道结构化响应与验证页面。
#[test]
fn chinese_sources() {
    use litboard_net::{CancelToken, HttpResponse, MockHttpClient};
    use litboard_research::{DiscoveryQuery, DiscoverySource::*, LiveDiscoveryClient};
    let mock = MockHttpClient::default();
    // 这里模拟结构化题录接口，官方浏览器站与 OpenAIRE 另有专项回归。
    let client = LiveDiscoveryClient::new(std::sync::Arc::new(mock.clone()))
        .with_cn_endpoints("https://example.org/pubscholar".into(), "https://example.org/cnki".into(), "https://example.org/wanfang".into())
        .with_cqvip_endpoint("https://example.org/cqvip".into());
    for source in [PubScholar, Cnki, Wanfang, Cqvip] {
        let query = DiscoveryQuery { query: "研究".into(), sources: vec![source], per_source: 8, year_from: None, year_to: None };
        let data = serde_json::json!({"data":{"rows":[{"articleTitle":"文献研究","id":"1234","year":2025}]}});
        for body in [data.to_string(), "<html>验证码</html>".into()] {
            mock.push_response(Ok(HttpResponse { status: 200, body: body.into_bytes(), headers: Default::default() }));
        }
        let report = client.search(&query, &CancelToken::new()).unwrap();
        assert_eq!(report.candidates.len(),1,"{source:?} {:?}",report.statuses);
        assert_eq!(report.candidates[0].work.title, "文献研究");
        let blocked = client.search(&query, &CancelToken::new()).unwrap();
        assert!(blocked.statuses[0].error.as_ref().unwrap().contains("浏览器"));
        assert!(blocked.statuses[0].browser_url.as_ref().unwrap().starts_with("https://"));
    }
    assert_eq!(mock.recorded_requests().len(), 8);
}

/// 无验证记录时用户点击安装也只能收到拒绝提示。
#[test]
fn forbid_unverified_install() {
    let mut app = AppState::with_synthetic_count(0);
    let action = UiAction::Integration(litboard_ui::IntegrationAction::InstallUpdate);
    assert!(app.dispatch(action).toast.unwrap().contains("尚未验证"));
}

/// 在书内追加测试用柱状图。
fn with_chart(bytes: Vec<u8>) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut image = Vec::new();
    let mut encoder = png::Encoder::new(&mut image, 320, 96);
    encoder.set_color(png::ColorType::Rgb);
    let mut rgb = vec![246u8; 320 * 96 * 3];
    for (i, height) in [24, 33, 52, 49, 68, 80, 73, 84].into_iter().enumerate() {
        for y in (90 - height)..90 {
            for x in (i * 40 + 6)..(i * 40 + 34) {
                let offset = (y * 320 + x) * 3;
                rgb[offset..offset + 3].copy_from_slice(&[85, 102, 214]);
            }
        }
    }
    encoder.write_header().unwrap().write_image_data(&rgb).unwrap();
    let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    zip.start_file("OEBPS/text/chart.png", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(&image).unwrap();
    zip.finish().unwrap().into_inner()
}

/// 确认分段后的重复中文句子可按节点恢复。
#[test]
fn persist_sentence_range() {
    use litboard_library::WorkspaceService;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.import_bibtex_text("@book{e, title={CFI}, year={2025}}");
    svc.save_incremental().unwrap();
    let paper = svc.workspace().papers[0].clone();
    drop(svc);
    let chapter = SampleEpubChapter::new("c", "C", "<h2>前言</h2><p>重复。</p><p>甲。<b>重复。</b></p>", "");
    let doc = EpubDocument::open(&build_sample_epub("Book", &[chapter])).unwrap();
    let mut view = build_epub_view_state(&doc, &paper, "tab");
    epub_select_range(&doc, &mut view, 2, 2, 5);
    assert_eq!(view.selected_text, "重复。");
    let mut app = AppState::open_library(root, root).unwrap();
    app.save_epub_annotation(&paper.id, "highlight", 0xffd400, &view.selected_text, "",
        &view.selected_cfi, Some(&doc), 0, &mut Default::default()).unwrap();
    drop(app);
    let svc = WorkspaceService::open(root, root).unwrap();
    let position = &svc.workspace().papers[0].pdf_annotations[0].position;
    assert_eq!(position.cfi.as_deref(), Some(view.selected_cfi.as_str()));
    let range = doc.resolve_location(position.cfi.as_deref(), None, None).range.unwrap();
    assert_eq!((range.start_node,range.start_offset,range.end_offset), (3,0,3));
    assert!(position.text_anchor.as_ref().unwrap().prefix.ends_with("甲。"));
}

/// 检查主要英文页面及其空间分配。
#[test]
fn primary_screens() {
    let mut app = AppState::with_synthetic_count(12);
    app.dispatch(UiAction::SetLanguage(UiLanguage::EnUs));
    let mut screen = Screen { view: app.view.clone(), epub: None, actions: vec![] };
    screen.view.settings_open = true;
    snapshot(&mut screen, "settings-en");
    screen.view.settings.active_tab = litboard_ui::SettingsTab::Prefs;
    snapshot(&mut screen, "prefs-en");
    screen.view.settings_open = false;
    screen.view.right_panel = RightPanelTab::AiAssistant;
    screen.view.right_sidebar_collapsed = false;
    screen.view.right_sidebar_width = 410.;
    snapshot(&mut screen, "ai-en");
    let id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::OpenPaperReader(id));
    screen.view = app.view;
    snapshot(&mut screen, "reader-en");
}

/// 检查英文结果列表和操作按钮。
fn snapshot_discovery_en(app: &AppState) {
    let mut en = app.view.clone();
    en.language = UiLanguage::EnUs;
    assert_eq!(en.integrations.discovery.rows.len(), 1);
    snapshot(&mut Screen { view: en, epub: None, actions: vec![] }, "discovery-en");
}
