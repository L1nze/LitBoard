//! 使用合成 SQLite 验证 MCP stdio 查询、续页、预算和只读边界。

use litboard_mcp::{MAX_RESPONSE_BYTES, McpServer, SqliteLibraryStore, serve_stdio};
use litboard_search::{FulltextEntry, FulltextStore};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::io::Cursor;

#[path = "readonly_compat/windows.rs"]
mod windows;

struct Sample {
    dir: tempfile::TempDir,
    writer: FulltextStore,
}

impl Sample {
    /// 创建带全文索引的隔离文献库。
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(dir.path().join("litboard.sqlite")).unwrap();
        litboard_search::init_fulltext_schema(&conn).unwrap();
        let writer = FulltextStore::from_connection(conn, false);
        Self { dir, writer }
    }

    /// 写入合成元数据和单个附件索引。
    fn insert(&self, paper: Value, pages: &[String]) {
        let id = paper["id"].as_str().unwrap();
        self.writer
            .connection()
            .execute(
                "INSERT INTO papers(id, data, deleted_at) VALUES (?1, ?2, ?3)",
                params![id, paper.to_string(), paper["deletedAt"].as_i64()],
            )
            .unwrap();
        if !pages.is_empty() {
            let attachment = &paper["attachments"][0];
            let method = if attachment["kind"] == "epub" { "epub" } else { "mupdf" };
            self.writer
                .put(&FulltextEntry {
                    paper_id: id.into(),
                    attachment_id: attachment["id"].as_str().unwrap().into(),
                    fingerprint: "f".repeat(64),
                    method: method.into(),
                    pages: pages.to_vec(),
                    updated_at: 1,
                })
                .unwrap();
        }
    }

    /// 关闭合成库的写连接并以只读重新打开。
    fn read(self) -> (tempfile::TempDir, McpServer<SqliteLibraryStore>) {
        let Self { dir, writer } = self;
        drop(writer);
        let store = SqliteLibraryStore::open(&dir.path().join("litboard.sqlite")).unwrap();
        (dir, McpServer::new(store))
    }
}

/// 发送真实行协议并检查完整结果体的字节预算。
fn rpc(server: &McpServer<SqliteLibraryStore>, name: &str, args: Value) -> Value {
    let request = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":name, "arguments":args}});
    let mut wire = Vec::new();
    serve_stdio(server, Cursor::new(request.to_string()), &mut wire).unwrap();
    assert!(wire.len() < 50_000, "stdio 行长 {}", wire.len());
    let reply: Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(reply["id"], 1);
    let body = reply.get("result").or_else(|| reply.get("error")).unwrap();
    assert!(body.to_string().len() <= MAX_RESPONSE_BYTES);
    reply
}

/// 解析成功工具结果中的 JSON 文本。
fn tool(server: &McpServer<SqliteLibraryStore>, name: &str, args: Value) -> Value {
    let reply = rpc(server, name, args);
    assert!(reply.get("error").is_none(), "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// 创建可选哈希和路径的合成附件。
fn paper(id: &str, attachment: &str, identity: Value) -> Value {
    let mut entry = json!({"id":attachment, "kind":"pdf", "path":"private.pdf"});
    entry.as_object_mut().unwrap().extend(identity.as_object().unwrap().clone());
    json!({"id":id, "attachments":[entry]})
}

#[test]
/// 核对整词、跨行词及同内容挂载地址。
fn fulltext_modes_and_attachment_identity() {
    let sample = Sample::new();
    let hash = "ae".repeat(32);
    sample.insert(paper("a", "main", json!({"fingerprint":hash})), &["rain".into(), "AI archi-\ntecture".into()]);
    sample.insert(paper("b", "copy", json!({"cloudHash":hash.to_uppercase()})), &["rain".into(), "AI ca\u{ad}nonical".into()]);
    sample.insert(paper("c", "other", json!({})), &["rain".into()]);
    let mut gone = paper("gone", "gone", json!({"fingerprint":hash}));
    gone["deletedAt"] = json!(1);
    sample.insert(gone, &["AI".into()]);
    let (_dir, server) = sample.read();
    let auto = tool(&server, "search_fulltext", json!({"query":"AI"}));
    assert_eq!(auto["total"], 1);
    assert_eq!(auto["matchMode"], "word");
    assert_eq!(auto["coverage"], json!({"indexed":3, "attachments":3}));
    assert_eq!(auto["matchedAttachments"], 2);
    assert_eq!(auto["hits"][0]["fingerprint"], hash);
    assert_eq!(
        auto["hits"][0]["locations"],
        json!([
            {"paperId":"a", "attachmentId":"main", "pages":[2]}, {"paperId":"b", "attachmentId":"copy", "pages":[2]}
        ])
    );
    assert_eq!(auto["hits"][0]["snippets"][0]["text"], "⟪AI⟫ architecture");
    for (query, mode, total) in [("AI", "word", 1), ("AI", "substring", 2), ("architecture", "word", 1), ("canonical", "auto", 1)] {
        assert_eq!(tool(&server, "search_fulltext", json!({"query":query,"matchMode":mode}))["total"], total);
    }
    assert!(rpc(&server, "search_fulltext", json!({"query":"AI", "matchMode":"invalid"}))["error"].is_object());
}

#[test]
/// 核对缺失下标、空键与 Unicode 错误路径。
fn oversized_missing_identifiers_and_errors() {
    let sample = Sample::new();
    sample.insert(json!({"id":"blank", "key":""}), &[]);
    let (dir, server) = sample.read();
    let db = dir.path().join("litboard.sqlite");
    let before = std::fs::read(&db).unwrap();
    let long = "文".repeat(48_000);
    let ids = json!(["", long, "", "absent"]);
    let first = tool(&server, "export_bibtex", json!({"ids":ids}));
    assert_eq!(first["total"], 0);
    assert_eq!(first["missing"], json!([""]));
    assert_eq!(first["nextOffset"], 1);
    let second = tool(&server, "export_bibtex", json!({"ids":ids,"cursor":first["nextCursor"],"limit":1}));
    assert_eq!(second["missingIndices"], json!([1]));
    assert_eq!(second["nextOffset"], 2);
    let last = tool(&server, "export_bibtex", json!({"ids":ids,"offset":2}));
    assert_eq!(last["missing"], json!(["absent"]));
    assert_eq!(last["complete"], true);
    for (name, args) in [
        ("search_fulltext", json!({"query":long})),
        ("read_paper_pages", json!({"paperId":long})),
        ("get_paper", json!({"id":"blank", "field":long})),
    ] {
        assert!(rpc(&server, name, args)["error"].is_object());
    }
    assert!(rpc(&server, &long, json!({}))["error"].is_object());
    assert_eq!(std::fs::read(db).unwrap(), before);
}

#[test]
/// 候选页超限即使零匹配也标记总数不精确。
fn fulltext_truncated_candidate_window() {
    let sample = Sample::new();
    for n in 0..6 {
        sample.insert(paper(&format!("p{n}"), "a", json!({})), &vec!["beta before alpha".to_owned(); 400]);
    }
    let (_dir, server) = sample.read();
    let result = tool(&server, "search_fulltext", json!({"query":"alpha beta"}));
    assert_eq!(result["total"], 0);
    assert_eq!(result["truncated"], true);
    assert_eq!(result["totalIsExact"], false);
}

#[test]
/// 对没有附件列的老库读取空键索引。
fn legacy_database_without_attachment_column() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("litboard.sqlite");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE papers(id TEXT, data TEXT);
        CREATE TABLE pdf_text(paper_id TEXT, pages TEXT);
        INSERT INTO papers VALUES ('legacy', '{\"id\":\"legacy\"}');
        INSERT INTO pdf_text VALUES ('legacy', '[\"AI methods\"]');",
    )
    .unwrap();
    drop(conn);
    let server = McpServer::new(SqliteLibraryStore::open(&db).unwrap());
    let result = tool(&server, "search_fulltext", json!({"query":"AI"}));
    assert_eq!(result["hits"][0]["attachmentId"], "");
    let read = tool(&server, "read_paper_pages", json!({"paperId":"legacy", "attachmentId":""}));
    assert_eq!(read["pages"][0]["text"], "AI methods");
}
