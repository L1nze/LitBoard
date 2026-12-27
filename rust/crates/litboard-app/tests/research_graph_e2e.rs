//! AI 调研全链路与纯 Rust 引文图端到端测试（含离屏视觉渲染验证、计划证据校验、图谱构建与会话分叉）。

use cpui::{Context, Locale, Offscreen, TextScale};
use litboard_agent::ApiDialect;
use litboard_app::LitBoardApp;
use litboard_research::{AuthorEntry, ResearchWork};
use litboard_ui::{
    AgentAction, GraphColorMode, RightPanelTab, ThemePreset, UiAction, UiLanguage, install_translations,
    theme_for_preset,
};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// 启动顺序返回 SSE 响应的本机回环 HTTP 测试服务。
fn spawn_sse_server(responses: Vec<Vec<String>>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        for frames in responses {
            let Ok((mut stream, _)) = listener.accept() else { break };
            drain_req(&mut stream);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            for frame in frames {
                let _ = stream.write_all(frame.as_bytes());
                let _ = stream.write_all(b"\n\n");
                let _ = stream.flush();
            }
        }
    });
    (base, handle)
}

/// 读尽单次 HTTP 请求头和正文，防止连接提前重置。
fn drain_req(stream: &mut TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut len = 0usize;
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = rest.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        line.clear();
    }
    if len > 0 {
        let mut buf = vec![0u8; len];
        let _ = reader.read_exact(&mut buf);
    }
}

/// 将 CPUI 离屏快照像素编码为 RGBA8 PNG，供人工/AI 视觉自检。
fn save_snapshot_png(path: &Path, width: u32, height: u32, pixels: &[u32]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = File::create(path).expect("create png");
    let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        rgba.push(((p >> 16) & 0xff) as u8);
        rgba.push(((p >> 8) & 0xff) as u8);
        rgba.push((p & 0xff) as u8);
        rgba.push(((p >> 24) & 0xff) as u8);
    }
    writer.write_image_data(&rgba).expect("png data");
}

/// 离屏渲染两帧并按环境变量可选导出 PNG，返回不同像素颜色数。
fn render_and_maybe_export(app: &mut LitBoardApp, preset: ThemePreset, file_name: &str) -> usize {
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(preset));
    ctx.frame(&mut target, app);
    ctx.frame(&mut target, app);
    let snap = target.snapshot();
    if let Ok(dir) = std::env::var("LITBOARD_RESEARCH_SHOT_DIR") {
        save_snapshot_png(&Path::new(&dir).join(file_name), snap.width, snap.height, &snap.pixels);
    }
    let uniq: HashSet<u32> = snap.pixels.iter().step_by(31).copied().collect();
    uniq.len()
}

/// 导出同一合成引文图的中文和大字英文界面。
fn capture_graph_widths(app: &mut LitBoardApp) {
    let Some(dir) = std::env::var_os("LITBOARD_RESEARCH_SHOT_DIR") else { return };
    let dir = std::path::PathBuf::from(dir);
    let view = &app.state.view;
    let saved = (view.language, view.settings.language_id.clone(), view.settings.font_scale_pct);
    let original_title = view.graph_view.title.clone();
    for (language, scale, (w, h), file) in [
        (UiLanguage::ZhCn, 100, (1600.0, 900.0), "citation-graph-1600-zh.png"),
        (UiLanguage::EnUs, 125, (1120.0, 640.0), "citation-graph-1120-en-125.png"),
    ] {
        let view = &mut app.state.view;
        view.language = language;
        view.settings.language_id = language.tag().into();
        view.settings.font_scale_pct = scale;
        let (locale, title) = match language {
            UiLanguage::ZhCn => (Locale::zh_cn(), "引文网络 · 测试文献"),
            UiLanguage::EnUs => (Locale::en(), "Citation graph · test papers"),
        };
        view.graph_view.title = title.into();
        capture_graph_window(app, locale, scale, (w, h), &dir.join(file));
    }
    let view = &mut app.state.view;
    (view.language, view.settings.language_id, view.settings.font_scale_pct) = saved;
    view.graph_view.title = original_title;
}

/// 以明确的字号和地区设置渲染一张引文图。
fn capture_graph_window(app: &mut LitBoardApp, locale: Locale, scale: u16, (w, h): (f32, f32), file: &Path) {
    let mut target = Offscreen::new(w, h, 1.0).unwrap();
    let mut ctx = Context::new(theme_for_preset(ThemePreset::EverforestLight));
    ctx.set_locale(locale);
    let text_scale = TextScale::Fixed(litboard_ui::settings_state::effective_text_scale(scale));
    ctx.set_text_scale(text_scale);
    ctx.frame(&mut target, app);
    ctx.frame(&mut target, app);
    assert_eq!(ctx.text_scale(), text_scale);
    let shot = target.snapshot();
    save_snapshot_png(file, shot.width, shot.height, &shot.pixels);
}

/// 向调研库插入一篇尚未收入主库的外部候选论文，并建立跨节点引文边。
fn seed_external_research_work(app: &LitBoardApp, cited_id: &str) {
    let Some(db) = &app.state.research_db else { return };
    let ext = ResearchWork {
        id: "W_EXT_SURVEY_2025".into(),
        doi: "10.1038/s41586-025-99999-x".into(),
        title: "Pure-Rust Citation Graph Layout for Large-Scale Literature Reviews".into(),
        year: Some(2025),
        source_name: "Nature Methods".into(),
        abstract_text: "A pure-Rust force-directed citation layout with zero embedding dependency.".into(),
        cited_by: 420,
        authors: vec![AuthorEntry { name: "Lin, Z.".into(), orcid: None }],
        refs: vec![cited_id.to_owned()],
        ..ResearchWork::default()
    };
    db.with_db_mut(|d| d.upsert_works(&[ext])).expect("upsert external work");
}

/// 验证引用图渲染、配色切换和文献入库。
#[test]
fn open_citation_graph_renders_vector_canvas_toggles_color_and_collects_work() {
    install_translations();
    let mut app = LitBoardApp::with_synthetic_count(24);
    let first_id = app.state.view.visible_papers[0].id.as_str().to_owned();
    seed_external_research_work(&app, &first_id);

    app.state.dispatch(UiAction::Agent(AgentAction::OpenCitationGraph));
    assert!(app.state.view.graph_view.open);
    assert!(app.state.view.graph_view.nodes.len() >= 10);
    assert!(!app.state.view.graph_view.edges.is_empty());

    let light_colors = render_and_maybe_export(&mut app, ThemePreset::AcademicSlate, "citation_graph_light_year.png");
    assert!(light_colors > 24, "light citation graph canvas should render rich vector colors");
    capture_graph_widths(&mut app);

    app.state.dispatch(UiAction::SetThemePreset(ThemePreset::CatppuccinMocha));
    app.state.view.graph_view.color_mode = GraphColorMode::ByCommunity;
    app.state.view.graph_view.selected_node_id = Some("W_EXT_SURVEY_2025".into());
    let dark_colors = render_and_maybe_export(&mut app, ThemePreset::CatppuccinMocha, "citation_graph_dark_community.png");
    assert!(dark_colors > 24, "dark community citation graph should render rich vector colors");

    let before = app.state.view.visible_papers.len();
    let fx = app.state.dispatch(UiAction::Agent(AgentAction::CollectGraphWork("W_EXT_SURVEY_2025".into())));
    assert!(fx.toast.as_deref().unwrap_or("").contains("收入正式主文献库"));
    assert_eq!(app.state.view.visible_papers.len(), before + 1);
}

/// 构造检索、更新调研计划、构图和最终回复的 SSE 夹具。
fn research_plan_responses(seed_id: &str) -> Vec<Vec<String>> {
    let step1 = vec![
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_r1","function":{"name":"search_research","arguments":"{\"limit\":5}"}}]}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let step2 = vec![
        format!(
            r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"call_p1","function":{{"name":"update_research_plan","arguments":"{{\"goal\":\"梳理关键引文脉络\",\"steps\":[{{\"id\":\"s1\",\"content\":\"检索核心种子文献\",\"status\":\"completed\",\"evidenceIds\":[\"c1\"]}},{{\"id\":\"s2\",\"content\":\"构建并分析引文网络\",\"status\":\"in_progress\",\"evidenceIds\":[]}}]}}"}}}},{{"index":1,"id":"call_g1","function":{{"name":"build_graph","arguments":"{{\"seed_ids\":[\"{seed_id}\"],\"depth\":2,\"max_nodes\":20}}"}}}}]}}}}]}}"#
        ),
        "data: [DONE]".into(),
    ];
    let step3 = vec![
        r#"data: {"choices":[{"delta":{"content":"已完成文献脉络梳理 [c1]，并构建了引文网络图谱。"}}],"usage":{"prompt_tokens":140,"completion_tokens":36}}"#.into(),
        "data: [DONE]".into(),
    ];
    vec![step1, step2, step3]
}

/// 校验调研计划、图谱与引用投影。
fn assert_research_plan_and_graph(app: &LitBoardApp, seed_id: &str, first_target: &str) {
    let plan = app.state.view.agent.plan.as_ref().expect("research plan should be projected");
    assert_eq!(plan.steps.iter().filter(|s| s.status == "completed").count(), 1);
    assert_eq!(plan.steps.len(), 2);
    let summary = app.state.view.agent.latest_graph_summary.as_ref().expect("graph summary should be projected");
    assert!(summary.node_count >= 2);
    assert!(app.state.view.graph_view.nodes.iter().any(|n| n.id == seed_id && n.seed));
    assert!(app.state.view.graph_view.nodes.iter().any(|n| n.id == first_target));
    assert!(app.state.view.agent.messages.iter().any(|m| m.content.contains("[c1]")));
}

/// 校验在首条消息处创建独立的会话分叉。
fn assert_session_fork(app: &mut LitBoardApp) {
    let orig_session = app.state.view.agent.active_session_id.clone().expect("active session");
    let orig_count = app.state.view.agent.sessions.len();
    let fx = app.state.dispatch(UiAction::Agent(AgentAction::ForkSessionAt(0)));
    assert!(fx.toast.as_deref().unwrap_or("").contains("分叉"));
    assert_eq!(app.state.view.agent.sessions.len(), orig_count + 1);
    assert_ne!(app.state.view.agent.active_session_id.as_deref(), Some(orig_session.as_str()));
}

/// 验证调研 SSE 工作流、离屏渲染以及会话分叉。
#[test]
fn live_sse_research_plan_and_graph_workflow_with_session_fork() {
    install_translations();
    let mut app = LitBoardApp::with_synthetic_count(18);
    // 使用真实有出边的种子，孤立种子不应带回任意其他文献。
    let references = app.state.research_db.as_ref().unwrap().with_db(|db| db.get_refs_snapshot()).unwrap();
    let seed_id = references.keys().min().expect("synthetic work with references").clone();
    let first_target = references[&seed_id][0].clone();
    let (base, handle) = spawn_sse_server(research_plan_responses(&seed_id));
    app.state.configure_agent_provider(base, "sk-res", "gpt-4o-mini", Some(ApiDialect::Chat));
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
    app.state.dispatch(UiAction::SendAgentPrompt("请调研当前库中的关键引文脉络并生成引文图".into()));

    let deadline = Instant::now() + Duration::from_secs(5);
    while app.state.view.agent.is_streaming && Instant::now() < deadline {
        let _ = app.state.poll_agent_events();
        thread::sleep(Duration::from_millis(15));
    }
    let _ = handle.join();

    assert_research_plan_and_graph(&app, &seed_id, &first_target);
    let panel_colors = render_and_maybe_export(&mut app, ThemePreset::AcademicSlate, "ai_panel_research_plan.png");
    assert!(panel_colors > 24);
    assert_session_fork(&mut app);
}
