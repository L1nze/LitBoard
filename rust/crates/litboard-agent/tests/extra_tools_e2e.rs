//! 6 类补充 AI 工具与中文源检索端到端测试：精读总结、实体补全、Scopus、TinyFish 学术搜索、PDF 渲染与中文路由。

use litboard_agent::{
    ApprovalLedger, PermissionMode, ResearchToolDeps, SessionStore,
    ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, register_research_tools,
};
use litboard_net::{CancelToken, LiveHttpClient};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_protocol::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_research::{LiveDiscoveryClient, SharedResearchDb, contains_cjk};
use litboard_search::{FulltextEntry, FulltextStore, SharedFulltextStore};
use litboard_types::{AttachmentId, PaperId};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

/// 启动模拟多学术 API（OpenAlex 补全 / Scopus / TinyFish / 中文源）的回环 HTTP 服务。
fn spawn_academic_mock_server(max_requests: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        for _ in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let (path, headers) = read_req_path_and_headers(&mut stream);
            let body = route_mock_response(&path, &headers);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (base, handle)
}

/// 读取请求路径与请求头（供验证 `X-ELS-APIKey` 等头字段）。
fn read_req_path_and_headers(stream: &mut TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (mut headers, mut len, mut line) = (String::new(), 0usize, String::new());
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = rest.trim().parse().unwrap_or(0);
        }
        headers.push_str(&line);
        if line == "\r\n" || line == "\n" { break; }
        line.clear();
    }
    if len > 0 {
        let mut buf = vec![0u8; len];
        let _ = reader.read_exact(&mut buf);
    }
    (path, headers)
}

/// 根据请求路径返回对应学术 API 模拟 JSON。
fn route_mock_response(path: &str, headers: &str) -> String {
    if path.starts_with("/autocomplete/authors") {
        return json!({ "results": [{ "id": "https://openalex.org/A5023888391", "display_name": "Geoffrey Hinton", "hint": "University of Toronto", "works_count": 420, "cited_by_count": 850000 }] }).to_string();
    }
    if path.starts_with("/content/search/scopus") {
        assert!(headers.to_ascii_lowercase().contains("x-els-apikey: els-test-key"), "missing Scopus API key header");
        return json!({ "search-results": { "entry": [{ "eid": "2-s2.0-851999", "dc:title": "Scopus Indexed Rust Paper", "prism:doi": "10.1016/j.scopus.2025.01", "prism:coverDate": "2025-03-01", "dc:creator": "Wang L.", "prism:publicationName": "Future Generation Computer Systems", "citedby-count": "42" }] } }).to_string();
    }
    if path.starts_with("/tinyfish") {
        return json!({ "results": [
            { "title": "Academic arXiv Preprint", "url": "https://arxiv.org/abs/2501.12345", "snippet": "Valid academic result", "year": 2025 },
            { "title": "Blocked Non-Academic Site", "url": "https://spam.example.com/ad", "snippet": "Should be filtered out" }
        ] }).to_string();
    }
    if path.starts_with("/cnki") {
        return json!({ "records": [{ "id": "CNKI_001", "title": "基于图神经网络的引文脉络分析", "authors": "张三; 李四", "year": 2024, "journal": "计算机学报", "doi": "10.11897/SP.J.1016.2024.001", "citedBy": 38 }] }).to_string();
    }
    if path.starts_with("/wanfang") {
        return json!({ "data": [{ "id": "WF_002", "title": "面向文献综述的纯 Rust 引文图布局", "authors": ["王五"], "year": 2025, "journal": "软件学报", "citedBy": 19 }] }).to_string();
    }
    if path.starts_with("/pubscholar") {
        return json!({ "results": [{ "id": "PS_001", "title": "基于图神经网络的引文脉络分析", "authors": "张三, 李四", "year": 2024, "journal": "计算机学报", "doi": "10.11897/SP.J.1016.2024.001" }] }).to_string();
    }
    json!({ "results": [] }).to_string()
}

/// 构造包含本地 PDF 附件与批注的测试主库快照及全文索引。
fn build_workspace_with_pdf(pdf_path: &std::path::Path) -> (Arc<WorkspaceSnapshot>, Arc<SharedFulltextStore>) {
    let pid = PaperId::new("p_sum_1").expect("pid");
    let att_id = AttachmentId::new("att_pdf_1").expect("att");
    let mut p: PaperSnapshot = serde_json::from_value(json!({
        "id": "p_sum_1",
        "pdfAnnotations": [{
            "id": "ann_1", "type": "highlight", "color": "#fbbf24",
            "text": "Zero embedding pipeline", "comment": "重点方法",
            "position": { "pageIndex": 0, "rects": [] }, "createdAt": 1, "updatedAt": 1
        }]
    })).expect("paper");
    p.title = "Local-First Rust Architecture".into();
    p.authors = vec!["Chen, W.".into()];
    p.year = Some(2025);
    p.abstract_text = "Pure Rust desktop workspace with zero embedding overhead.".into();
    p.notes = "关键亮点：零 unsafe 与全离线。".into();
    p.attachments.push(AttachmentSnapshot {
        id: att_id.clone(), kind: "pdf".into(), file_name: "sample.pdf".into(),
        path: pdf_path.to_string_lossy().into_owned(), fingerprint: String::new(),
        cloud_name: String::new(), sync_signature: String::new(), source_library_id: String::new(),
        zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
    });
    let ft = FulltextStore::open_in_memory().expect("ft");
    let long_page = "Pure Rust citation engine. ".repeat(60);
    ft.put(&FulltextEntry {
        paper_id: pid.as_str().into(), attachment_id: att_id.as_str().into(),
        fingerprint: String::new(), method: "pdf".into(), pages: vec![long_page], updated_at: 1,
    }).expect("put");
    let ws = Arc::new(WorkspaceSnapshot {
        papers: vec![p], notes: Vec::new(), folders: Vec::new(),
        saved_searches: Vec::new(), tag_colors: Default::default(), tag_color_records: Vec::new(),
    });
    (ws, Arc::new(SharedFulltextStore::new(ft)))
}

/// 执行只读工具并提取返回 JSON。
fn run_read(reg: &ToolRegistry, name: &str, args: Value, ctx: &mut ToolExecutionContext<'_>) -> Value {
    match reg.execute(name, &args, ctx).expect("tool execute") {
        ToolOutcome::ReadOnly(v) => v,
        ToolOutcome::DomainCommand { .. } => panic!("expected read-only tool"),
    }
}

#[test]
fn six_extra_tools_and_chinese_discovery_routing_work_end_to_end() {
    assert!(contains_cjk("图神经网络引文分析"));
    assert!(!contains_cjk("citation graph layout"));

    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-extra-tools-{stamp}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf_bytes = build_sample_pdf("Test PDF", &[SamplePageSpec::new(600.0, 800.0, &["Page 1 Content"]), SamplePageSpec::new(600.0, 800.0, &["Page 2 Content"])], &[]);
    let pdf_path = dir.join("sample.pdf");
    std::fs::write(&pdf_path, &pdf_bytes).expect("write pdf");

    let store = SessionStore::at_workspace_root(&dir);
    let (entry, _) = store.create("补充工具测试", "gpt-4o").expect("session");
    store.save_attachment(&entry.id, "upload.pdf", &pdf_bytes, "application/pdf", "PDF").expect("save pdf");

    let (base, handle) = spawn_academic_mock_server(7);
    let http: Arc<dyn litboard_net::HttpClient> = Arc::new(LiveHttpClient::for_llm());
    let db = Arc::new(SharedResearchDb::open_in_memory().expect("db"));
    let (ws, ft) = build_workspace_with_pdf(&pdf_path);
    let cancel = CancelToken::new();

    // 1) 未配置 Scopus Key / 未启用 TinyFish 时返回清晰引导
    let mut reg_unconf = ToolRegistry::with_defaults();
    register_research_tools(&mut reg_unconf, ResearchToolDeps {
        workspace: Arc::clone(&ws), fulltext: Some(Arc::clone(&ft)), research_db: Arc::clone(&db),
        http: Arc::clone(&http), discovery: LiveDiscoveryClient::new(Arc::clone(&http)),
        graph_slot: Arc::new(Mutex::new(None)), session_store: Some(store.clone()),
        web_search: WebSearchConfig { enabled: false, api_key: String::new(), base_url: format!("{base}/tinyfish") },
        cancel: cancel.clone(),
    });
    let mut ledger = ApprovalLedger::default();
    let mut ctx = ToolExecutionContext { session_id: &entry.id, turn_id: "t1", call_id: "c1", permission_mode: PermissionMode::Auto, approvals: &mut ledger, cancel: &cancel };
    let scopus_unconf = run_read(&reg_unconf, "search_scopus", json!({ "query": "rust" }), &mut ctx);
    assert_eq!(scopus_unconf["configured"], false);
    let web_off = run_read(&reg_unconf, "web_search", json!({ "query": "rust" }), &mut ctx);
    assert_eq!(web_off["enabled"], false);

    // 2) 全量配置：测试 summarize_paper + autocomplete_entity + search_scopus + web_search + PDF 渲染 + 中文源路由
    let disc = LiveDiscoveryClient::new(Arc::clone(&http))
        .with_endpoints(base.clone(), base.clone(), base.clone())
        .with_cn_endpoints(format!("{base}/pubscholar"), format!("{base}/cnki"), format!("{base}/wanfang"))
        .with_scopus(base.clone(), "els-test-key".into());
    let mut reg = ToolRegistry::with_defaults();
    register_research_tools(&mut reg, ResearchToolDeps {
        workspace: ws, fulltext: Some(ft), research_db: Arc::clone(&db), http, discovery: disc,
        graph_slot: Arc::new(Mutex::new(None)), session_store: Some(store.clone()),
        web_search: WebSearchConfig { enabled: true, api_key: "tf-key".into(), base_url: format!("{base}/tinyfish") },
        cancel: cancel.clone(),
    });

    let sum = run_read(&reg, "summarize_paper", json!({ "paperId": "p_sum_1", "maxChars": 500 }), &mut ctx);
    assert_eq!(sum["truncated"], true);
    assert_eq!(sum["annotations"].as_array().unwrap().len(), 1);

    let ac = run_read(&reg, "autocomplete_entity", json!({ "entityType": "authors", "query": "Hinton" }), &mut ctx);
    assert_eq!(ac["results"][0]["id"], "A5023888391");

    let scop = run_read(&reg, "search_scopus", json!({ "query": "rust", "yearFrom": 2024 }), &mut ctx);
    assert_eq!(scop["configured"], true);
    assert_eq!(scop["count"], 1);

    let web = run_read(&reg, "web_search", json!({ "query": "citation graph" }), &mut ctx);
    assert_eq!(web["count"], 1);
    assert_eq!(web["filteredOut"], 1, "non-academic domain must be filtered out");

    let cn = run_read(&reg, "find_literature", json!({ "query": "图神经网络引文分析" }), &mut ctx);
    assert_eq!(cn["count"], 2, "CNKI + PubScholar duplicate merged + Wanfang kept");

    let paper_png = run_read(&reg, "render_pdf_pages", json!({ "paperId": "p_sum_1", "pages": [1, 2], "scale": 1.2 }), &mut ctx);
    assert_eq!(paper_png["renderedCount"], 2);
    assert!(paper_png["images"][0]["dataUrl"].as_str().unwrap().starts_with("data:image/png;base64,"));

    let sess_png = run_read(&reg, "render_session_pdf_pages", json!({ "file": "upload.pdf", "pages": [1] }), &mut ctx);
    assert_eq!(sess_png["renderedCount"], 1);
    assert!(reg.execute("render_session_pdf_pages", &json!({ "file": "../escape.pdf", "pages": [1] }), &mut ctx).is_err());

    let _ = handle.join();
    let _ = std::fs::remove_dir_all(&dir);
}
