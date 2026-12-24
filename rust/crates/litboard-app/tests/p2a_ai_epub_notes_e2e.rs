//! P2-A 端到端集成测试与视觉离屏截图验证：AI 实时上下文胶囊与深链、EPUB 专属阅读器与朗读、主题笔记与过期摘录同步。

#![forbid(unsafe_code)]

use cpui::{App as CpuiApp, Context, Offscreen, Ui};
use litboard_app::{
    AppState, DispatchEffects, LitBoardApp,
    epub_ops::{EpubTtsController, TtsAdvanceOutcome, TtsBackend, build_epub_view_state, split_tts_sentences},
    excerpt_sync::{ExcerptMeta, build_excerpt_block, build_excerpt_locate_url},
};
use litboard_library::WorkspaceService;
use litboard_model::{AnnotationSnapshot, normalize_paper};
use litboard_protocol::AnnotationPositionSnapshot;
use litboard_reader_epub::{EpubDocument, SampleEpubChapter, build_sample_epub};
use litboard_ui::{
    AgentAction, AgentMessageView, RightPanelTab, ThemePreset, UiAction, UiPalette, install_translations, theme_for_preset,
    epub_reader::{EpubAction, EpubReaderViewState, EpubTheme, chapter_progress_label, render_epub_view},
};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 创建进程内唯一临时测试目录。
fn make_temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-p2a-{tag}-{ns}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 确定性朗读后端测试替身（记录所有朗读/暂停/恢复/停止事件）。
#[derive(Default)]
struct MockTtsBackend { events: Mutex<Vec<String>> }

impl TtsBackend for MockTtsBackend {
    fn speak(&self, text: &str, rate_x10: u8) -> Result<(), String> { self.events.lock().expect("lock").push(format!("speak@{rate_x10}:{text}")); Ok(()) }
    fn pause(&self) -> Result<(), String> { self.events.lock().expect("lock").push("pause".into()); Ok(()) }
    fn resume(&self) -> Result<(), String> { self.events.lock().expect("lock").push("resume".into()); Ok(()) }
    fn stop(&self) -> Result<(), String> { self.events.lock().expect("lock").push("stop".into()); Ok(()) }
}

/// 一次性本地模拟 SSE 服务端：捕获发往 LLM 的完整 HTTP 请求体并返回含 `litboard://` 链接的回复。
fn spawn_mock_llm_server(reply: String) -> (String, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let captured = Arc::new(Mutex::new(String::new()));
    let cap_bg = Arc::clone(&captured);
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stream.read(&mut chunk) {
                if n == 0 { break; }
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let hdr = String::from_utf8_lossy(&raw[..pos]).to_ascii_lowercase();
                    let cl: usize = hdr.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
                    if raw.len() >= pos + 4 + cl { break; }
                }
            }
            *cap_bg.lock().expect("lock") = String::from_utf8_lossy(&raw).into_owned();
            let sse = format!(
                "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\ndata: [DONE]\n\n",
                serde_json::to_string(&reply).expect("json")
            );
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}", sse.len());
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (format!("http://127.0.0.1:{}/v1", addr.port()), captured)
}

/// 验证发送的选区上下文及阅读深链。
#[test]
fn ai_context_chips_preamble_and_litboard_deep_link_jump() {
    let mut state = AppState::with_synthetic_count(6);
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tab_id = state.view.active_tab_id.clone().expect("tab");
    verify_selection_context(&mut state, &pid, &tab_id);
    let (base_url, captured) = spawn_mock_llm_server(format!("详见 [第2页](litboard://paper/{}?page=2)", pid.as_str()));
    state.configure_agent_provider(base_url, "test-key", "gpt-4o-mini", None);
    state.dispatch(UiAction::SendAgentPrompt("总结划选段落".into()));
    for _ in 0..80 {
        let _ = state.poll_agent_events();
        if !state.view.agent.is_streaming { break; }
        thread::sleep(Duration::from_millis(25));
    }
    let sent = captured.lock().expect("lock").clone();
    assert!(sent.contains("1.2ms scroll") && sent.contains(pid.as_str()), "LLM body missing context: {sent}");
    state.dispatch(UiAction::CloseReaderTab(tab_id));
    let fx = state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(format!("litboard://paper/{}?page=2", pid.as_str()))));
    assert!(fx.toast.as_deref().unwrap_or("").contains("第 2 页"));
    let active = state.view.active_tab_id.clone().expect("reopened");
    let tab = state.view.reader_tabs.iter().find(|t| t.id == active).expect("tab");
    assert_eq!(tab.page_index, 1);
}

/// 验证阅读页与选区页分别显示。
fn verify_selection_context(state: &mut AppState, pid: &litboard_types::PaperId, tab_id: &str) {
    let tab = state.view.reader_tabs.iter_mut().find(|tab| tab.id == tab_id).expect("opened PDF");
    (tab.page_index, tab.selection_page_index) = (1, 0);
    tab.excerpt_text = "Pure Rust CPU-rendered workspace achieves 1.2ms scroll.".into();
    let preamble = state.build_agent_context_preamble();
    assert!(preamble.contains(pid.as_str()) && preamble.contains("第 2/2 页") && preamble.contains("1.2ms scroll"));
    assert!(preamble.contains("已划选内容（第 1 页）"));
    state.dispatch(UiAction::Agent(AgentAction::ToggleContextChip("selection".into())));
    assert!(!state.build_agent_context_preamble().contains("1.2ms scroll"));
    state.dispatch(UiAction::Agent(AgentAction::ToggleContextChip("selection".into())));
}

#[test]
fn epub_reader_typography_search_cfi_sqlite_and_tts() {
    let dir = make_temp_dir("epub");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open");
    svc.import_bibtex_text("@book{e2025, title={Rust EPUB Handbook}, author={Lin, Wei}, year={2025}}");
    svc.save_incremental().expect("save");
    drop(svc);
    let epub_bytes = build_sample_epub("Rust EPUB Handbook", &[
        SampleEpubChapter { id: "ch1".into(), title: "Chapter 1 Intro".into(), body_html: "<h1>Intro</h1><p>Attention mechanisms drive modern retrieval. Second sentence here!</p>".into(), css: String::new() },
        SampleEpubChapter { id: "ch2".into(), title: "Chapter 2 Blank".into(), body_html: "<p> </p>".into(), css: String::new() },
        SampleEpubChapter { id: "ch3".into(), title: "Chapter 3 Eval".into(), body_html: "<h1>Eval</h1><p>Sparse attention cuts memory overhead. Final evaluation concludes.</p>".into(), css: String::new() },
    ]);
    let doc = EpubDocument::open(&epub_bytes).expect("open epub");
    let mut app = AppState::open_library(&dir, &dir).expect("app open");
    let pid = app.view.visible_papers[0].id.clone();
    let paper = litboard_library::WorkspaceService::open(&dir, &dir).expect("ws").workspace().papers[0].clone();
    let mut view = build_epub_view_state(&doc, &paper, "tab_epub_1");
    let mock_tts = Arc::new(MockTtsBackend::default());
    let mut tts = EpubTtsController::new(mock_tts.clone());
    let mut fx = DispatchEffects::default();
    assert_eq!(chapter_progress_label(1, 8), "第 2/8 章 · 25%");
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::SetFontSize(30), &mut fx);
    assert_eq!(view.prefs.font_size, 24);
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::SetTheme(EpubTheme::Sepia), &mut fx);
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::Search("attention".into()), &mut fx);
    assert_eq!(view.search_matches.len(), 2);
    assert_eq!(view.chapter_index, 0);
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::NextMatch, &mut fx);
    assert_eq!(view.chapter_index, 2);
    let first_p = view.chapter_paragraphs[0].clone();
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::SelectParagraph { para_idx: 0, text: first_p }, &mut fx);
    assert!(view.popover_open && view.selected_cfi.starts_with("epubcfi("));
    let (cfi, sel_text) = (view.selected_cfi.clone(), view.selected_text.clone());
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::SaveAnnotation { kind: "highlight".into(), color_hex: 0x34d399, text: sel_text.clone(), comment: "EPUB 核心批注".into(), cfi: cfi.clone() }, &mut fx);
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::TtsSetRateX10(15), &mut fx);
    app.dispatch_epub_action(&doc, &mut view, &mut tts, EpubAction::TtsPlayPause, &mut fx);
    assert!(tts.is_playing() && view.tts_playing);
    let _ = tts.toggle_pause(); assert!(tts.is_paused()); let _ = tts.toggle_pause();
    assert_eq!(split_tts_sentences("你好世界！第二句。Third?").len(), 3);
    tts.start_chapter(0, 3, &doc.chapters()[0].plain_text).expect("start ch0");
    let mut adv = TtsAdvanceOutcome::BookFinished;
    for _ in 0..4 { adv = tts.advance_next(|i| doc.chapters().get(i).map(|c| c.plain_text.clone())).expect("adv"); if matches!(adv, TtsAdvanceOutcome::AdvancedChapter(_)) { break; } }
    assert_eq!(adv, TtsAdvanceOutcome::AdvancedChapter(2), "must skip blank ch2 and advance to ch3");
    drop(app);
    let reopened = WorkspaceService::open(&dir, &dir).expect("reopen");
    let ann = reopened.workspace().papers.iter().find(|p| p.id == pid).expect("paper").pdf_annotations.last().expect("ann");
    assert_eq!(ann.position.cfi.as_deref(), Some(cfi.as_str()));
    assert_eq!(ann.position.text_anchor.as_ref().map(|a| a.exact.as_str()), Some(sel_text.as_str()));
    drop(reopened); let _ = fs::remove_dir_all(&dir);
}

#[test]
fn topic_notes_stale_excerpt_sync_and_backlink_e2e() {
    let dir = make_temp_dir("notes");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open");
    svc.import_bibtex_text("@article{n2025, title={Advanced Notes Paper}, author={Zhao, Ming}, year={2025}}");
    let mut p = svc.workspace().papers[0].clone();
    p.pdf_annotations.push(AnnotationSnapshot {
        id: "ann_live".into(), attachment_id: "att_1".into(), source_library_id: None, zotero_key: None,
        kind: "highlight".into(), color: "#ffd400".into(), text: "Initial quote".into(), comment: "Old note".into(),
        position: AnnotationPositionSnapshot { page_index: Some(0), rects: vec![[0.0; 4]], cfi: None, text_anchor: None, points: None },
        tags: Vec::new(), image_path: None, cloud_name: None, cloud_hash: None, cloud_size: None, source_status: None, created_at: 1000, updated_at: 1000,
    });
    normalize_paper(&mut p);
    let pid = p.id.clone();
    svc.upsert_paper(p);
    svc.save_incremental().expect("save");
    drop(svc);
    let b1 = build_excerpt_block(&ExcerptMeta { v: 1, paper_id: pid.as_str().into(), paper_title: "Advanced Notes Paper".into(), attachment_id: "att_1".into(), annotation_id: "ann_live".into(), page_index: Some(0), epubcfi: String::new(), source_updated_at: Some(1000), kept: false }, "Initial quote", "Old note");
    let b2 = build_excerpt_block(&ExcerptMeta { v: 1, paper_id: pid.as_str().into(), paper_title: "Advanced Notes Paper".into(), attachment_id: "att_1".into(), annotation_id: "ann_gone".into(), page_index: Some(0), epubcfi: String::new(), source_updated_at: Some(1000), kept: false }, "Ghost quote", "");
    let mut app = AppState::open_library(&dir, &dir).expect("app");
    app.dispatch(UiAction::Agent(AgentAction::CreateTopicNote { title: "跨文献综述".into(), content: format!("{b1}\n\n{b2}") }));
    let topic_id = app.view.agent.notes_extra.topic_notes[0].id.clone();
    drop(app);
    let mut svc2 = WorkspaceService::open(&dir, &dir).expect("reopen ws");
    let mut p2 = svc2.workspace().papers[0].clone();
    p2.pdf_annotations[0].text = "Updated quote".into();
    p2.pdf_annotations[0].updated_at = 2000;
    svc2.upsert_paper(p2);
    svc2.save_incremental().expect("save2");
    drop(svc2);
    let mut app2 = AppState::open_library(&dir, &dir).expect("app2");
    assert_eq!(app2.view.agent.notes_extra.topic_notes.len(), 1);
    assert_eq!(app2.view.agent.notes_extra.stale_items.len(), 2);
    app2.dispatch(UiAction::Agent(AgentAction::KeepStaleExcerpt { note_id: topic_id.clone(), annotation_id: "ann_live".into() }));
    assert!(app2.view.agent.notes_extra.stale_items.iter().all(|s| s.annotation_id != "ann_live"));
    app2.dispatch(UiAction::Agent(AgentAction::RemoveStaleExcerpt { note_id: topic_id.clone(), annotation_id: "ann_gone".into() }));
    assert!(app2.view.agent.notes_extra.stale_items.is_empty());
    drop(app2);
    let mut svc3 = WorkspaceService::open(&dir, &dir).expect("reopen ws3");
    let mut p3 = svc3.workspace().papers[0].clone();
    p3.pdf_annotations[0].text = "Final synced quote".into();
    p3.pdf_annotations[0].updated_at = 3000;
    svc3.upsert_paper(p3);
    svc3.save_incremental().expect("save3");
    drop(svc3);
    let mut app3 = AppState::open_library(&dir, &dir).expect("app3");
    assert_eq!(app3.view.agent.notes_extra.stale_items.len(), 1);
    app3.dispatch(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: topic_id.clone(), annotation_id: "ann_live".into() }));
    assert!(app3.view.agent.notes_extra.topic_notes[0].content.contains("Final synced quote"));
    assert!(app3.view.agent.notes_extra.stale_items.is_empty());
    let back_url = build_excerpt_locate_url(&ExcerptMeta { v: 1, paper_id: pid.as_str().into(), page_index: Some(0), annotation_id: "ann_live".into(), ..ExcerptMeta::default() });
    let fx = app3.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(back_url)));
    assert!(fx.toast.is_some());
    drop(app3);
    let _ = fs::remove_dir_all(&dir);
}

/// 包装独立 EPUB 视图以便通过 CPUI `Offscreen` 离屏渲染截图。
struct EpubHarnessApp { view: EpubReaderViewState, palette: UiPalette }

impl CpuiApp for EpubHarnessApp {
    fn ui(&mut self, ui: &mut Ui<'_>) { let _ = render_epub_view(ui, &mut self.view, &self.palette); }
}

/// 将 CPUI 离屏帧缓冲区编码保存为标准 RGBA8 PNG 文件。
fn save_snapshot_png(path: &Path, w: u32, h: u32, pixels: &[u32]) {
    let mut enc = png::Encoder::new(BufWriter::new(File::create(path).expect("png")), w, h);
    enc.set_color(png::ColorType::Rgba); enc.set_depth(png::BitDepth::Eight);
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels { rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]); }
    enc.write_header().expect("hdr").write_image_data(&rgba).expect("write");
}

#[test]
fn render_p2a_visual_audit_screenshots() {
    install_translations();
    let out_dir = std::env::temp_dir().join("litboard-p2a-audit");
    fs::create_dir_all(&out_dir).expect("mkdir");
    // 1. AI Context Chips + litboard:// link screenshot
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::LinearLight));
    let mut app = LitBoardApp::with_synthetic_count(12);
    let pid = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    if let Some(t) = app.state.view.reader_tabs.first_mut() {
        t.page_index = 1;
        t.excerpt_text = "Pure Rust CPU-rendered workspace achieves 1.2ms virtual table scroll.".into();
    }
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
    app.state.view.agent.messages.push(AgentMessageView {
        role: "assistant".into(),
        content: format!("核心结论见 [↩ 跳转到第 2 页](litboard://paper/{}?page=2) 与引用对比。", pid.as_str()),
        reasoning: None, tool_calls: Vec::new(),
    });
    ctx.frame(&mut target, &mut app);
    let s1 = target.snapshot();
    save_snapshot_png(&out_dir.join("p2a-ai-context-chips.png"), s1.width, s1.height, &s1.pixels);
    // 2. Standalone EPUB Reader screenshot
    let epub_bytes = build_sample_epub("Rust Academic EPUB Reader", &[
        SampleEpubChapter { id: "ch1".into(), title: "1. Introduction to Native Rust Readers".into(), body_html: "<p>Native Rust EPUB typography ensures crisp layout and instant chapter navigation.</p><p>CFI anchors persist highlights reliably across sessions and sync devices.</p>".into(), css: String::new() },
        SampleEpubChapter { id: "ch2".into(), title: "2. Cross-Chapter Full-Book Search".into(), body_html: "<p>Search highlights jump seamlessly across chapters with exact CFI offsets.</p>".into(), css: String::new() },
    ]);
    let doc = EpubDocument::open(&epub_bytes).expect("epub");
    let mut epub_view = build_epub_view_state(&doc, &litboard_app::build_synthetic_workspace(1).papers[0], "tab_epub_vis");
    let mut tts = EpubTtsController::new(Arc::new(MockTtsBackend::default()));
    let mut fx = DispatchEffects::default();
    app.state.dispatch_epub_action(&doc, &mut epub_view, &mut tts, EpubAction::SetTheme(EpubTheme::Sepia), &mut fx);
    app.state.dispatch_epub_action(&doc, &mut epub_view, &mut tts, EpubAction::SetFontSize(18), &mut fx);
    app.state.dispatch_epub_action(&doc, &mut epub_view, &mut tts, EpubAction::Search("CFI".into()), &mut fx);
    let first_vis_p = epub_view.chapter_paragraphs[0].clone();
    app.state.dispatch_epub_action(&doc, &mut epub_view, &mut tts, EpubAction::SelectParagraph { para_idx: 0, text: first_vis_p }, &mut fx);
    app.state.dispatch_epub_action(&doc, &mut epub_view, &mut tts, EpubAction::TtsPlayPause, &mut fx);
    let mut epub_harness = EpubHarnessApp { view: epub_view, palette: UiPalette::for_preset(ThemePreset::LinearLight) };
    ctx.frame(&mut target, &mut epub_harness);
    let s2 = target.snapshot();
    save_snapshot_png(&out_dir.join("p2a-epub-reader.png"), s2.width, s2.height, &s2.pixels);
    // 3. Advanced Notes (Topic Notes + Stale Excerpts + Back-Link) screenshot
    let mut app3 = LitBoardApp::with_synthetic_count(8);
    app3.state.view.active_tab_id = None;
    let p3_id = app3.state.view.visible_papers[0].id.clone();
    let ex_block = build_excerpt_block(&ExcerptMeta { v: 1, paper_id: p3_id.as_str().into(), paper_title: "Sample".into(), attachment_id: "att_1".into(), annotation_id: "ann_deleted_demo".into(), page_index: Some(0), epubcfi: String::new(), source_updated_at: Some(999), kept: false }, "Cross-paper synthesis excerpt with back-link.", "对比实验关键发现");
    app3.state.dispatch(UiAction::Agent(AgentAction::CreateTopicNote { title: "多模态文献主题综述".into(), content: format!("## 核心结论\n\n{ex_block}") }));
    app3.state.view.agent.notes_extra.stale_items.insert(0, litboard_ui::ai_state::StaleExcerptItemView {
        note_id: app3.state.view.agent.notes_extra.topic_notes[0].id.clone(),
        annotation_id: "ann_changed_demo".into(), status: "changed".into(),
        preview: "Native CPU layout delivers sub-millisecond rendering.".into(),
        locate_url: format!("litboard://paper/{}?page=1", p3_id.as_str()),
    });
    ctx.frame(&mut target, &mut app3);
    let s3 = target.snapshot();
    save_snapshot_png(&out_dir.join("p2a-advanced-notes.png"), s3.width, s3.height, &s3.pixels);
    for name in ["p2a-ai-context-chips.png", "p2a-epub-reader.png", "p2a-advanced-notes.png"] { assert!(out_dir.join(name).is_file()); }
}
