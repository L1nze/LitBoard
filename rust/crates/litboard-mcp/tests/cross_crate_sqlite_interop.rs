//! 维度 6（跨 Crate 互操作）：`litboard-library` 写入同一 `litboard.sqlite`，`litboard-search` 检索与 `litboard-mcp` 只读 stdio 并发零锁冲突。

#![forbid(unsafe_code)]

use litboard_library::WorkspaceService;
use litboard_mcp::{McpServer, SqliteLibraryStore, serve_stdio};
use litboard_model::PaperSnapshot;
use litboard_search::{
    FulltextEntry, FulltextRangeOptions, FulltextSearchOptions, FulltextStore, MatchMode,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

/// 执行一组 MCP stdio JSON-RPC 请求并解析全部返回行。
fn call_mcp_stdio<S: litboard_mcp::McpLibraryStore>(server: &McpServer<S>, reqs: &[Value]) -> Vec<Value> {
    let input = reqs.iter().map(|r| serde_json::to_string(r).expect("ser")).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    serve_stdio(server, Cursor::new(input.as_bytes()), &mut out).expect("serve_stdio");
    String::from_utf8(out).expect("utf8").lines().map(|l| serde_json::from_str(l).expect("json")).collect()
}

/// 从 MCP `tools/call` 响应中解出 JSON 载荷。
fn tool_json(resp: &Value) -> Value {
    let text = resp.pointer("/result/content/0/text").and_then(Value::as_str).expect("text");
    serde_json::from_str(text).expect("tool json")
}

/// 构造带 PDF 附件的测试文献。
fn paper_with_pdf(id: &str, key: &str, title: &str, tag: &str) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "key": key, "title": title, "year": 2025, "tags": [tag],
        "attachments": [{"id": format!("att_{id}"), "kind": "pdf", "fileName": "paper.pdf", "path": "attachments/paper.pdf", "addedAt": 100}],
        "addedAt": 100, "updatedAt": 100
    }))
    .expect("paper")
}

/// 往共享 `litboard.sqlite` 写入活跃与已删文献的全文索引。
fn seed_shared_fulltext(db_path: &Path, long_page: &str) -> FulltextStore {
    let conn = Connection::open(db_path).expect("search rw");
    conn.busy_timeout(Duration::from_millis(5000)).expect("timeout");
    let store = FulltextStore::from_connection(conn, false);
    store.put(&FulltextEntry {
        paper_id: "p_live".into(), attachment_id: "att_p_live".into(), fingerprint: "fp1".into(),
        method: "mupdf".into(),
        pages: vec!["Cross-crate archi-\ntecture with zero lock contention.".into(), long_page.to_owned()],
        updated_at: 200,
    }).expect("put live");
    store.put(&FulltextEntry {
        paper_id: "p_trash".into(), attachment_id: "att_p_trash".into(), fingerprint: "fp2".into(),
        method: "mupdf".into(), pages: vec!["architecture in deleted paper".into()], updated_at: 201,
    }).expect("put trash");
    store
}

/// 验证只读 `FulltextStore` 的 FTS5 断词、CJK 检索与 `fromChar` 分页续读。
fn verify_search_ro(db_path: &Path, long_page: &str) -> FulltextStore {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("search ro");
    conn.busy_timeout(Duration::from_millis(5000)).expect("timeout");
    let ro = FulltextStore::from_connection(conn, true);
    let hyp = ro.search("architecture", FulltextSearchOptions { match_mode: MatchMode::Word, ..Default::default() }).expect("hyp");
    assert_eq!((hyp.hits.len(), hyp.hits[0].paper_id.as_str()), (1, "p_live"));
    assert!(hyp.hits[0].snippets[0].text.contains("⟪architecture⟫"));
    let cjk = ro.search("检索", FulltextSearchOptions::default()).expect("cjk");
    assert_eq!((cjk.hits.len(), cjk.hits[0].pages.clone()), (1, vec![1]));
    let r1 = ro.get_range("p_live", "att_p_live", FulltextRangeOptions { from: 2, to: 2, cap_chars: 250, from_char: 0, legacy_fallback: false }).expect("r1").unwrap();
    let r2 = ro.get_range("p_live", "att_p_live", FulltextRangeOptions { from: 2, to: 2, cap_chars: 400, from_char: r1.pages[0].next_from_char.unwrap(), legacy_fallback: false }).expect("r2").unwrap();
    assert!(!r2.pages[0].truncated);
    assert_eq!(format!("{}{}", r1.pages[0].text.trim_end_matches("…[截断]"), r2.pages[0].text), long_page);
    ro
}

#[test]
fn library_search_and_mcp_readonly_share_live_sqlite_without_lock_conflicts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (cfg, lib) = (dir.path().join("cfg"), dir.path().join("lib"));
    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open library");
    svc.upsert_paper(paper_with_pdf("p_live", "live2025", "Rust SQLite Interop", "Interop"));
    svc.upsert_paper(paper_with_pdf("p_trash", "trash2025", "Deleted Interop Paper", "Interop"));
    assert!(svc.soft_delete_paper("p_trash", 2000));
    svc.save_incremental().expect("save initial");

    let db_path = lib.join("litboard.sqlite");
    let long_page = format!("{}{}", "中文检索测试".repeat(90), "TAIL_MARKER_END");
    let search_rw = seed_shared_fulltext(&db_path, &long_page);
    let search_ro = verify_search_ro(&db_path, &long_page);

    // 活跃读写并发下，MCP 只读连接执行 stdio 查询零锁冲突且立即可见新提交
    svc.upsert_paper(paper_with_pdf("p_added", "added2025", "Second Live Paper", "Interop"));
    svc.save_incremental().expect("concurrent write");
    let server = McpServer::new(SqliteLibraryStore::open(&db_path).expect("mcp ro"));
    let resps = call_mcp_stdio(&server, &[
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_papers","arguments":{"tag":"Interop"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_fulltext","arguments":{"query":"TAIL_MARKER_END"}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_paper_pages","arguments":{"paperId":"p_live","fromPage":2,"toPage":2}}}),
    ]);
    assert_eq!(tool_json(&resps[0])["total"], 2);
    assert_eq!(tool_json(&resps[1])["hits"][0]["pages"], json!([2]));
    assert!(tool_json(&resps[2])["pages"][0]["text"].as_str().unwrap().ends_with("TAIL_MARKER_END"));
    drop((server, search_ro, search_rw, svc));
}
