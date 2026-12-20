//! 真实 PDFium 渲染、鼠标划词叠加、框选 VLM 公式识别（OpenAI/Anthropic）与设置翻译端到端测试。

#![forbid(unsafe_code)]

use cpui::{Context, Offscreen};
use litboard_app::app_settings::AiProviderConfig;
use litboard_app::cred_vault::{cred_ai_provider_key, cred_translator_key};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_pdf::PdfDocument;
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::reader_types::ReaderToolMode;
use litboard_ui::{ReaderAction, UiAction, litboard_light_theme};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时目录。
fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos());
    std::env::temp_dir().join(format!("litboard-pdfium-e2e-{tag}-{ts}-{n}"))
}

/// 将 `Offscreen` 帧缓存 `0xAARRGGBB` 快照保存为标准 RGBA8 PNG 截图。
fn save_offscreen_png(target: &Offscreen, path: &Path) {
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    let snap = target.snapshot();
    let mut enc = png::Encoder::new(std::fs::File::create(path).expect("create png"), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    writer.write_image_data(&rgba).expect("png pixels");
}

/// 构造含本地真实 PDF 附件的文献库并打开 `LitBoardApp`。
fn open_app_with_pdf(dir: &Path, pdf_path: &Path, title: &str) -> (LitBoardApp, PaperId) {
    let mut svc = WorkspaceService::open(dir, dir).expect("open svc");
    let mut p: PaperSnapshot = serde_json::from_str(r#"{"id":"p_pdf_1"}"#).expect("paper");
    p.key = "pdfium2026".into();
    p.title = title.to_owned();
    p.authors = vec!["Vaswani, Ashish".into()];
    p.year = Some(2017);
    p.pdf_path = pdf_path.to_string_lossy().into_owned();
    p.pdf_file_name = pdf_path.file_name().and_then(|s| s.to_str()).unwrap_or("doc.pdf").into();
    p.attachments.push(AttachmentSnapshot {
        id: AttachmentId::new("att_pdf_1").expect("att"), kind: "pdf".into(),
        file_name: p.pdf_file_name.clone(), path: p.pdf_path.clone(), fingerprint: "a".repeat(64),
        cloud_name: String::new(), sync_signature: String::new(), source_library_id: String::new(),
        zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
    });
    svc.upsert_paper(p);
    svc.save_incremental().expect("save");
    drop(svc);
    (LitBoardApp::open_library(dir, dir).expect("open app"), PaperId::new("p_pdf_1").expect("pid"))
}

/// 启动本地 loopback HTTP Mock 服务，记录请求并返回固定 JSON 响应列表。
fn spawn_loopback_mock(responses: Vec<&'static str>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);
    thread::spawn(move || {
        for body in responses {
            let Ok((mut stream, _)) = listener.accept() else { break };
            cap_clone.lock().unwrap().push(read_http_request(&mut stream));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (format!("http://127.0.0.1:{port}/v1"), captured)
}

/// 读取完整 HTTP 请求（含 Header 与按 Content-Length 读取的 Body）。
fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let (mut buf, mut tmp, mut header_end, mut content_len) = (Vec::new(), [0u8; 4096], None, 0usize);
    while let Ok(n) = stream.read(&mut tmp) {
        if n == 0 { break; }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none() && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = Some(pos + 4);
            for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                if let Some((k, v)) = line.split_once(':') && k.eq_ignore_ascii_case("content-length") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        if let Some(he) = header_end && buf.len() >= he + content_len { break; }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// 在离屏 CPUI 画布中执行一次真实鼠标按下、拖拽与松手手势。
fn simulate_mouse_drag(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, p0: (f32, f32), p1: (f32, f32)) {
    ctx.input.pointer = Some(p0);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pressed = false;
    ctx.input.pointer = Some(p1);
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    ctx.input.released = false;
    ctx.frame(target, app);
}

/// 截图输出目录（位于 `rust/target/screenshots-pdfium`，不污染 git 仓库）。
fn screenshot_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots-pdfium")
}

/// 配置双协议（OpenAI + Anthropic）回环视觉服务商与凭据。
fn configure_loopback_providers(app: &mut LitBoardApp, base_url: &str) {
    app.state.settings.providers = vec![
        AiProviderConfig { id: "openai".into(), name: "OpenAI Vision".into(), protocol: "openai_chat".into(), base_url: base_url.into(), models: vec!["gpt-4o".into()] },
        AiProviderConfig { id: "claude".into(), name: "Claude Vision".into(), protocol: "anthropic".into(), base_url: base_url.into(), models: vec!["claude-3-7-sonnet".into()] },
    ];
    app.state.settings.active_provider_id = "openai".into();
    app.state.settings.active_model = "gpt-4o".into();
    app.state.credentials.set(&cred_ai_provider_key("openai"), "sk-openai-test").expect("k1");
    app.state.credentials.set(&cred_ai_provider_key("claude"), "sk-ant-test").expect("k2");
    app.state.credentials.set(&cred_translator_key("openai"), "sk-tr-secret").expect("k3");
}

/// 构建中英双语+公式样本文档并校验真实 PDFium 引擎处于活跃状态。
fn build_verified_bilingual_pdf(pdf_path: &Path) {
    let bytes = build_sample_pdf("Neural Attention Architecture", &[SamplePageSpec::new(595.0, 842.0, &[
        "Neural Attention Architecture for Fast Scientific Reading",
        "Scaled Dot-Product Attention computes softmax(QK^T / sqrt(d_k)) V.",
        "中文摘要：基于真实 PDFium 引擎的高清光栅化与精确字符级划词。",
    ])], &[("1. Introduction", 0)]);
    let doc = PdfDocument::open(&bytes).expect("open pdf");
    assert_eq!(doc.backend_info().name, "pdfium-render", "must load real pdfium.dll");
    assert!(doc.missing_pdfium_notice().is_none());
    std::fs::write(pdf_path, &bytes).expect("write pdf");
}

#[test]
fn pdfium_real_render_mouse_drag_selection_and_annotation_overlay() {
    let dir = temp_dir("drag");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("bilingual_math.pdf");
    build_verified_bilingual_pdf(&pdf_path);
    let (mut app, pid) = open_app_with_pdf(&dir, &pdf_path, "Neural Attention Architecture");
    litboard_ui::install_translations();
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    let (mut target, mut ctx) = (Offscreen::new(1280.0, 820.0, 1.0).expect("off"), Context::new(litboard_light_theme()));
    ctx.frame(&mut target, &mut app); ctx.frame(&mut target, &mut app);
    simulate_mouse_drag(&mut ctx, &mut target, &mut app, (360.0, 145.0), (830.0, 215.0));
    let excerpt = app.state.view.reader_tabs[0].excerpt_text.clone();
    assert!(excerpt.contains("Neural Attention"), "mouse drag hit: {excerpt:?}");
    assert!(!app.state.view.reader_tabs[0].selection_rects.is_empty());
    app.state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id, kind: "highlight".into(), color_hex: 0xffd400, text: excerpt, comment: "PDFium 真实划词批注".into(), write_back_pdf: false,
    }));
    assert_eq!(app.state.view.reader_tabs[0].page_ann_overlays.len(), 1);
    ctx.frame(&mut target, &mut app);
    save_offscreen_png(&target, &screenshot_dir().join("01_reader_bilingual_selected.png"));
    drop(app);
    assert_eq!(AppState::open_library(&dir, &dir).expect("reopen").view.visible_papers[0].annotations.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vlm_formula_crop_openai_and_anthropic_loopback_e2e() {
    let dir = temp_dir("vlm");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("formula.pdf");
    let bytes = build_sample_pdf("Formula Test", &[SamplePageSpec::new(595.0, 842.0, &["Attention(Q,K,V) = softmax(QK^T / sqrt(d_k)) V"])], &[]);
    std::fs::write(&pdf_path, &bytes).expect("write pdf");
    let openai_resp = r#"{"choices":[{"message":{"content":"$$\n\\text{Attention}(Q,K,V) = \\text{softmax}\\left(\\frac{QK^T}{\\sqrt{d_k}}\\right)V\n$$"}}]}"#;
    let anthropic_resp = r#"{"content":[{"type":"text","text":"$$E = mc^2 + \\sum_{i=1}^{N} x_i$$"}]}"#;
    let (base_url, captured) = spawn_loopback_mock(vec![openai_resp, anthropic_resp]);
    let (mut app, pid) = open_app_with_pdf(&dir, &pdf_path, "Formula Test");
    configure_loopback_providers(&mut app, &base_url);
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    app.state.view.reader_tabs[0].tool_mode = ReaderToolMode::FormulaCrop;
    app.state.dispatch(UiAction::Reader(ReaderAction::CropRecognizeFormula { tab_id: tab_id.clone(), norm_rect_bp: [800, 600, 8200, 1800] }));
    assert!(app.state.view.reader_tabs[0].vlm_result.contains("\\frac{QK^T}"));
    app.state.settings.active_provider_id = "claude".into();
    app.state.settings.active_model = "claude-3-7-sonnet".into();
    app.state.dispatch(UiAction::Reader(ReaderAction::CropRecognizeFormula { tab_id, norm_rect_bp: [800, 600, 8200, 1800] }));
    assert!(app.state.view.reader_tabs[0].vlm_result.contains("\\sum_{i=1}^{N}"));
    let reqs = captured.lock().unwrap();
    assert!(reqs[0].contains("data:image/png;base64,iVBORw0KGgo"));
    assert!(reqs[1].contains("x-api-key: sk-ant-test") && reqs[1].contains("iVBORw0KGgo"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_wired_translation_and_auto_translate_loopback_e2e() {
    let dir = temp_dir("tr");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("tr.pdf");
    let bytes = build_sample_pdf("Translation Test", &[SamplePageSpec::new(595.0, 842.0, &["Transformers dispense with recurrence entirely."])], &[]);
    std::fs::write(&pdf_path, &bytes).expect("write pdf");
    let (base_url, captured) = spawn_loopback_mock(vec![r#"{"choices":[{"message":{"content":"Transformer 完全摒弃了循环结构。"}}]}"#]);
    let (mut app, pid) = open_app_with_pdf(&dir, &pdf_path, "Translation Test");
    app.state.settings.translator_provider = "openai".into();
    app.state.settings.translator_target = "zh".into();
    app.state.settings.translator_model = "gpt-4o-mini".into();
    configure_loopback_providers(&mut app, &base_url);
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleAutoTranslate { tab_id: tab_id.clone(), enabled: true }));
    app.state.dispatch(UiAction::Reader(ReaderAction::SelectRectOnPage { tab_id, norm_rect_bp: [500, 400, 9200, 1600] }));
    let tab = &app.state.view.reader_tabs[0];
    assert!(tab.excerpt_text.contains("Transformers"));
    assert_eq!(tab.translate_result, "Transformer 完全摒弃了循环结构。");
    assert_eq!(tab.translator_provider_label, "OpenAI 翻译");
    assert!(captured.lock().unwrap()[0].contains("Bearer sk-tr-secret"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 渲染 2 帧离屏画面并将 PNG 截图写入 `rust/target/screenshots-pdfium/`。
fn render_and_save(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, name: &str) {
    ctx.frame(target, app);
    ctx.frame(target, app);
    save_offscreen_png(target, &screenshot_dir().join(name));
}

#[test]
fn real_arxiv_paper_pdfium_render_and_visual_screenshots() {
    let arxiv_pdf = std::env::temp_dir().join("litboard_arxiv_1706_03762.pdf");
    if !arxiv_pdf.is_file() { return; }
    let dir = temp_dir("arxiv");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let tr = r#"{"choices":[{"message":{"content":"我们提出了一种全新的简单网络架构 Transformer，完全基于注意力机制，摒弃了循环与卷积结构。"}}]}"#;
    let vlm = r####"{"choices":[{"message":{"content":"### Scaled Dot-Product Attention\n\n$$\n\\text{Attention}(Q, K, V) = \\text{softmax}\\left(\\frac{QK^T}{\\sqrt{d_k}}\\right)V\n$$"}}]}"####;
    let (base_url, _) = spawn_loopback_mock(vec![tr, vlm]);
    let (mut app, pid) = open_app_with_pdf(&dir, &arxiv_pdf, "Attention Is All You Need (Vaswani et al., 2017)");
    app.state.settings.translator_provider = "openai".into();
    configure_loopback_providers(&mut app, &base_url);
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    let tab_id = app.state.view.active_tab_id.clone().expect("tab");
    assert!(app.state.view.reader_tabs[0].page_text.contains("Attention Is All You Need"));
    app.state.dispatch(UiAction::Reader(ReaderAction::ToggleAutoTranslate { tab_id: tab_id.clone(), enabled: true }));
    app.state.dispatch(UiAction::Reader(ReaderAction::SelectRectOnPage { tab_id: tab_id.clone(), norm_rect_bp: [1600, 5950, 8400, 6450] }));
    let sel_text = app.state.view.reader_tabs[0].excerpt_text.clone();
    assert!(!sel_text.is_empty());
    app.state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation { tab_id: tab_id.clone(), kind: "highlight".into(), color_hex: 0xffd400, text: sel_text, comment: "Transformer 核心架构贡献".into(), write_back_pdf: false }));
    app.state.dispatch(UiAction::Reader(ReaderAction::CropRecognizeFormula { tab_id: tab_id.clone(), norm_rect_bp: [1600, 800, 8400, 1700] }));
    litboard_ui::install_translations();
    let (mut target, mut ctx) = (Offscreen::new(1280.0, 820.0, 1.0).expect("off"), Context::new(litboard_light_theme()));
    render_and_save(&mut ctx, &mut target, &mut app, "02_arxiv_p1_reader_full.png");
    app.state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.clone(), page_1based: 4 }));
    app.state.dispatch(UiAction::Reader(ReaderAction::SearchInPage { tab_id, query: "Attention".into() }));
    assert!(!app.state.view.reader_tabs[0].search_hit_rects.is_empty());
    render_and_save(&mut ctx, &mut target, &mut app, "03_arxiv_p4_formulas_diagrams.png");
    let _ = std::fs::remove_dir_all(&dir);
}
