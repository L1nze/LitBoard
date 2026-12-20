//! `litboard-mcp` 完整 stdio JSON-RPC 2.0 往返测试（覆盖 SQLite 样本与 WorkspaceSnapshot）。

use litboard_mcp::{McpServer, MemoryLibraryStore, SqliteLibraryStore, serve_stdio};
use litboard_protocol::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_types::{AttachmentId, PaperId};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

fn run_rpc_session<S: litboard_mcp::McpLibraryStore>(
    server: &McpServer<S>,
    requests: &[Value],
) -> Vec<Value> {
    let input = requests
        .iter()
        .map(|r| serde_json::to_string(r).expect("serialize"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    serve_stdio(server, Cursor::new(input.as_bytes()), &mut out).expect("serve stdio");
    String::from_utf8(out)
        .expect("utf8")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("json line"))
        .collect()
}

fn parse_tool_payload(resp: &Value) -> Value {
    let text = resp
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("tool content text");
    serde_json::from_str(text).expect("tool json")
}

fn make_paper(id: &str, key: &str, title: &str, year: i64) -> PaperSnapshot {
    PaperSnapshot {
        id: PaperId::new(id).expect("id"),
        key: key.into(),
        key_pinned: false,
        entry_type: "article".into(),
        source_type: String::new(),
        original_type: String::new(),
        bibtex_flavor: "bibtex".into(),
        title: title.into(),
        creators: Vec::new(),
        authors: vec!["Zhang, Wei".into()],
        date: year.to_string(),
        access_date: String::new(),
        year: Some(year),
        venue: "Craft Journal".into(),
        volume: "1".into(),
        issue: "2".into(),
        pages: "10-20".into(),
        publisher: String::new(),
        place: String::new(),
        series: String::new(),
        journal_abbreviation: String::new(),
        issn: String::new(),
        isbn: String::new(),
        edition: String::new(),
        language: "en".into(),
        bibtex_extra: BTreeMap::new(),
        doi: format!("10.1000/{id}"),
        url: String::new(),
        abstract_text: "Abstract body.".into(),
        citations: None,
        citation_source: String::new(),
        citation_updated_at: String::new(),
        oa_url: String::new(),
        openalex_id: String::new(),
        pdf_file_name: "p.pdf".into(),
        pdf_path: "/secret/local/p.pdf".into(),
        pdf_fingerprint: String::new(),
        pdf_cloud_name: String::new(),
        pdf_sync_signature: String::new(),
        attachments: vec![AttachmentSnapshot {
            id: AttachmentId::new(format!("att_{id}")).expect("att"),
            kind: "pdf".into(),
            file_name: "p.pdf".into(),
            path: "/secret/local/p.pdf".into(),
            fingerprint: String::new(),
            cloud_name: String::new(),
            sync_signature: String::new(),
            source_library_id: String::new(),
            zotero_key: None,
            cloud_hash: None,
            cloud_size: None,
            added_at: 100,
        }],
        source_library_id: String::new(),
        source_meta: BTreeMap::new(),
        zotero_key: String::new(),
        zotero_attachment_key: String::new(),
        folder_ids: Vec::new(),
        related_ids: Vec::new(),
        research_ids: Vec::new(),
        tags: vec!["Rust".into()],
        status: "reading".into(),
        rating: 4,
        notes: String::new(),
        pdf_annotations: Vec::new(),
        journal_rank: None,
        journal_rank_checked_at: None,
        added_at: 100,
        updated_at: 200,
        last_read_at: None,
        deleted_at: None,
    }
}

#[test]
fn stdio_roundtrip_covers_initialize_pagination_continuation_and_bibtex() {
    let ws = WorkspaceSnapshot {
        papers: vec![
            make_paper("p1", "zhang2024a", "Alpha Rust Engine", 2024),
            make_paper("p2", "zhang2025b", "Beta Rust Engine", 2025),
            make_paper("p3", "zhang2026c", "Gamma Rust Engine", 2026),
        ],
        notes: Vec::new(),
        folders: Vec::new(),
        saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(),
        tag_color_records: Vec::new(),
    };
    let long_page = "A".repeat(4000) + "尾段文字";
    let store = MemoryLibraryStore::new(ws).with_pages("p1", "att_p1", vec![long_page.clone(), "Page 2".into()]);
    let server = McpServer::new(store);

    let responses = run_rpc_session(
        &server,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_papers","arguments":{"query":"Rust","limit":2}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_papers","arguments":{"query":"Rust","cursor":"offset:2","limit":2}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_paper","arguments":{"citekey":"ZHANG2024A"}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"read_paper_pages","arguments":{"paperId":"p1","fromPage":1,"toPage":2}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"read_paper_pages","arguments":{"paperId":"p1","fromPage":1,"fromChar":3500}}}),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"export_bibtex","arguments":{"ids":["p1","ZHANG2025B","nonexistent"]}}}),
        ],
    );
    assert_eq!(responses.len(), 8); // notifications/initialized 不返回
    assert_eq!(responses[0].pointer("/result/protocolVersion").and_then(Value::as_str), Some("2024-11-05"));
    assert_eq!(responses[1].pointer("/result/tools").and_then(Value::as_array).map(Vec::len), Some(5));

    let page1 = parse_tool_payload(&responses[2]);
    assert_eq!(page1["total"], 3);
    assert_eq!(page1["papers"].as_array().map(Vec::len), Some(2));
    assert_eq!(page1["nextCursor"], "offset:2");
    let page2 = parse_tool_payload(&responses[3]);
    assert_eq!(page2["papers"].as_array().map(Vec::len), Some(1));
    assert!(page2["nextCursor"].is_null());

    let detail = parse_tool_payload(&responses[4]);
    assert_eq!(detail["found"], true);
    assert!(detail["paper"].get("pdfPath").is_none()); // 不泄露本机路径

    let read1 = parse_tool_payload(&responses[5]);
    assert_eq!(read1["pages"][0]["charOffset"], 0);
    assert_eq!(read1["pages"][0]["charTotal"], 4004);
    assert_eq!(read1["pages"][0]["nextFromChar"], 3500);
    assert!(read1["pages"][0]["text"].as_str().expect("t").ends_with("…[截断]"));

    let read2 = parse_tool_payload(&responses[6]);
    assert_eq!(read2["pages"][0]["charOffset"], 3500);
    assert_eq!(read2["pages"][0]["charTotal"], 4004);
    assert!(read2["pages"][0]["nextFromChar"].is_null());
    assert!(read2["pages"][0]["text"].as_str().expect("t").ends_with("尾段文字"));

    let bib = parse_tool_payload(&responses[7]);
    assert_eq!(bib["total"], 2);
    assert_eq!(bib["count"], 2);
    assert_eq!(bib["missing"], json!(["nonexistent"]));
    assert!(bib["bibtex"].as_str().expect("bib").contains("@article{zhang2024a,"));
}

#[test]
fn sqlite_store_reads_stage0_v8_fixture_and_gzip_fulltext_over_stdio() {
    let seed_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/rust-migration/fixtures/sqlite-v8-seed.sql");
    let seed_sql = std::fs::read_to_string(&seed_path).expect("read seed sql");
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("litboard.sqlite");
    let conn = Connection::open(&db_path).expect("create db");
    conn.execute_batch(&seed_sql).expect("seed db");
    drop(conn);

    let store = SqliteLibraryStore::open(&db_path).expect("open ro");
    let server = McpServer::new(store);
    let responses = run_rpc_session(
        &server,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_papers","arguments":{"tag":"Rust"}}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_paper_pages","arguments":{"paperId":"p_active_1","fromPage":1,"toPage":2}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_fulltext","arguments":{"query":"中文全文索引"}}}),
        ],
    );
    let search = parse_tool_payload(&responses[0]);
    assert_eq!(search["total"], 1);
    assert_eq!(search["papers"][0]["id"], "p_active_1");

    let pages = parse_tool_payload(&responses[1]);
    assert_eq!(pages["indexed"], true);
    assert_eq!(pages["total"], 2);
    assert!(pages["pages"][1]["text"].as_str().expect("p2").contains("中文全文索引"));

    let ft = parse_tool_payload(&responses[2]);
    assert_eq!(ft["total"], 1);
    assert_eq!(ft["hits"][0]["pages"], json!([2]));

    // 兼容旧版 v5 明文 TEXT 存储的 pdf_text.pages
    let conn_v5 = Connection::open_in_memory().expect("mem");
    conn_v5.execute_batch(
        "CREATE TABLE papers(id TEXT PRIMARY KEY, data TEXT);
         CREATE TABLE pdf_text(paper_id TEXT, attachment_id TEXT, pages TEXT);
         INSERT INTO papers VALUES('p_v5', '{\"id\":\"p_v5\",\"title\":\"V5\",\"attachments\":[{\"id\":\"a1\",\"kind\":\"pdf\",\"fileName\":\"a.pdf\"}]}');
         INSERT INTO pdf_text VALUES('p_v5', 'a1', '[\"v5 plain text page\"]');",
    ).expect("seed v5");
    let srv_v5 = McpServer::new(SqliteLibraryStore::from_connection(conn_v5));
    let res_v5 = run_rpc_session(
        &srv_v5,
        &[json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_paper_pages","arguments":{"paperId":"p_v5","fromPage":1,"toPage":1}}})],
    );
    let p_v5 = parse_tool_payload(&res_v5[0]);
    assert_eq!(p_v5["indexed"], true);
    assert_eq!(p_v5["pages"][0]["text"], "v5 plain text page");
}
