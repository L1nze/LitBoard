//! `litboard-integrations` 集成测试：Zotero、翻译、期刊分区与 Word 引文刷新隔离。

use litboard_integrations::{
    BibliographyFieldPayload, CitationFieldPayload, CitationItemPayload, CitationStyleKind,
    DocumentFieldSnapshot, FieldRefreshOutcome, HttpRequest, HttpResponse, HttpTransport,
    IntegrationError, JournalQuery, JournalRankProvider, JournalRankService, TargetLang,
    TranslationProvider, TranslationRequest, TranslationService, WORD_PROTOCOL_VERSION,
    WordBridgeTransport, WordCommand, WordWireResponse, convert_zotero_field_code,
    decode_wire_response, encode_wire_request, extract_first_pdf_from_zip,
    format_bibliography_field_code, format_citation_field_code, merge_zotero_into_workspace,
    migrate_zotero_cloud_attachments, parse_bibliography_field_code, parse_citation_field_code,
    read_zotero_sqlite, refresh_document_citations, split_translation_chunks,
};
use litboard_protocol::WorkspaceSnapshot;
use rusqlite::Connection;
use std::collections::BTreeMap;

struct MockHttp {
    calls: usize,
    handler: Box<dyn FnMut(HttpRequest) -> HttpResponse>,
}

impl HttpTransport for MockHttp {
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        self.calls += 1;
        Ok((self.handler)(request))
    }
}

struct MockWordBridge {
    last_command: Option<WordCommand>,
}

impl WordBridgeTransport for MockWordBridge {
    fn invoke(
        &mut self,
        _document_id: &str,
        command: WordCommand,
    ) -> Result<WordWireResponse, IntegrationError> {
        self.last_command = Some(command);
        Ok(WordWireResponse {
            ok: true,
            request_id: "wr-1".into(),
            session_id: "ws-1".into(),
            result: String::new(),
            error: String::new(),
            legacy: false,
        })
    }
}

fn empty_ws() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(),
        notes: Vec::new(),
        folders: Vec::new(),
        saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(),
        tag_color_records: Vec::new(),
    }
}

fn build_stored_zip(file_name: &str, data: &[u8]) -> Vec<u8> {
    let name_bytes = file_name.as_bytes();
    let mut zip = Vec::new();
    zip.extend_from_slice(b"PK\x03\x04");
    zip.extend_from_slice(&20u16.to_le_bytes()); // version
    zip.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip.extend_from_slice(&0u16.to_le_bytes()); // STORE
    zip.extend_from_slice(&[0u8; 8]); // time/date/crc
    zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(name_bytes);
    zip.extend_from_slice(data);
    zip
}

#[test]
fn zotero_sqlite_idempotent_merge_and_cloud_zip_migration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("zotero.sqlite");
    let conn = Connection::open(&db_path).expect("open");
    conn.execute_batch(
        "CREATE TABLE libraries(libraryID INTEGER PRIMARY KEY);
         CREATE TABLE itemTypes(itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
         CREATE TABLE items(itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT);
         CREATE TABLE fields(fieldID INTEGER PRIMARY KEY, fieldName TEXT);
         CREATE TABLE itemDataValues(valueID INTEGER PRIMARY KEY, value TEXT);
         CREATE TABLE itemData(itemID INTEGER, fieldID INTEGER, valueID INTEGER);
         CREATE TABLE creators(creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT);
         CREATE TABLE itemCreators(itemID INTEGER, creatorID INTEGER, orderIndex INTEGER);
         CREATE TABLE itemAttachments(itemID INTEGER, parentItemID INTEGER, contentType TEXT, path TEXT);
         CREATE TABLE itemAnnotations(itemID INTEGER, parentItemID INTEGER, type TEXT, color TEXT, text TEXT, comment TEXT, pageLabel TEXT);
         CREATE TABLE itemNotes(itemID INTEGER, parentItemID INTEGER, title TEXT, note TEXT);
         INSERT INTO libraries VALUES (1);
         INSERT INTO itemTypes VALUES (1,'journalArticle'),(2,'attachment'),(3,'annotation'),(4,'note');
         INSERT INTO items VALUES (10,1,'ZPAP1'),(11,2,'ZATT1'),(12,3,'ZANN1'),(13,4,'ZNOT1');
         INSERT INTO fields VALUES (1,'title'),(2,'date'),(3,'DOI');
         INSERT INTO itemDataValues VALUES (1,'Rust Sync Paper'),(2,'2025-04'),(3,'10.1000/z1');
         INSERT INTO itemData VALUES (10,1,1),(10,2,2),(10,3,3);
         INSERT INTO creators VALUES (1,'Alice','Smith');
         INSERT INTO itemCreators VALUES (10,1,0);
         INSERT INTO itemAttachments VALUES (11,10,'application/pdf','storage:paper.pdf');
         INSERT INTO itemAnnotations VALUES (12,11,'highlight','#ffd400','Key finding','Check','2');
         INSERT INTO itemNotes VALUES (13,10,'Reading Note','<p>Great paper</p>');",
    )
    .expect("seed");
    drop(conn);

    let batch = read_zotero_sqlite(&db_path).expect("read sqlite");
    assert_eq!(batch.source_library_id, "zotero:1");
    assert_eq!(batch.items.len(), 1);

    let first = merge_zotero_into_workspace(&empty_ws(), &batch, 1000);
    assert_eq!(first.stats.papers_added, 1);
    assert_eq!(first.stats.attachments_added, 1);
    assert_eq!(first.stats.annotations_added, 1);
    assert_eq!(first.stats.notes_added, 1);

    // 本机编辑标题后重复导入：按 sourceLibraryId + zoteroKey 幂等补缺，不覆盖本地编辑
    let mut edited = first.workspace.clone();
    edited.papers[0].title = "User Local Title".into();
    let second = merge_zotero_into_workspace(&edited, &batch, 2000);
    assert_eq!(second.workspace.papers.len(), 1);
    assert_eq!(second.workspace.papers[0].title, "User Local Title");
    assert_eq!(second.stats.attachments_added, 0);
    assert_eq!(second.stats.annotations_added, 0);

    // 云端 ZIP 附件迁移
    let zip = build_stored_zip("paper.pdf", b"%PDF-1.7 test body");
    assert_eq!(extract_first_pdf_from_zip(&zip).expect("extract").name, "paper.pdf");
    let mut http = MockHttp {
        calls: 0,
        handler: Box::new(move |_| HttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: zip.clone(),
        }),
    };
    let mut ws = second.workspace;
    let report = migrate_zotero_cloud_attachments(
        &mut http,
        "https://dav.example/zotero",
        &BTreeMap::new(),
        &mut ws,
        &dir.path().join("pdfs"),
    )
    .expect("migrate");
    assert_eq!(report.downloaded, 1);
    assert!(std::path::Path::new(&ws.papers[0].pdf_path).exists());

    // 验证 ZIP 路径穿越文件名被消毒为纯文件名，且 Zotero deletedItems 被排除
    let evil_zip = build_stored_zip("../../evil.pdf", b"%PDF-1.7\n%%EOF");
    let extracted = litboard_integrations::extract_first_pdf_from_zip(&evil_zip).expect("extract");
    assert_eq!(extracted.name, "evil.pdf");

    let zdb2 = dir.path().join("zotero_del.sqlite");
    let c2 = Connection::open(&zdb2).expect("zdb2");
    c2.execute_batch(
        "CREATE TABLE libraries(libraryID INT);
         CREATE TABLE itemTypes(itemTypeID INT, typeName TEXT);
         CREATE TABLE items(itemID INT, itemTypeID INT, key TEXT);
         CREATE TABLE deletedItems(itemID INT);
         CREATE TABLE fields(fieldID INT, fieldName TEXT);
         CREATE TABLE itemDataValues(valueID INT, value TEXT);
         CREATE TABLE itemData(itemID INT, fieldID INT, valueID INT);
         CREATE TABLE creators(creatorID INT, firstName TEXT, lastName TEXT);
         CREATE TABLE itemCreators(itemID INT, creatorID INT, orderIndex INT);
         CREATE TABLE itemAttachments(itemID INT, parentItemID INT, contentType TEXT, path TEXT);
         CREATE TABLE itemAnnotations(itemID INT, parentItemID INT, type TEXT, color TEXT, text TEXT, comment TEXT, pageLabel TEXT);
         CREATE TABLE itemNotes(itemID INT, parentItemID INT, title TEXT, note TEXT);
         INSERT INTO libraries VALUES(1);
         INSERT INTO itemTypes VALUES(1, 'journalArticle');
         INSERT INTO items VALUES(1, 1, 'KEEP01'), (2, 1, 'TRASH2');
         INSERT INTO deletedItems VALUES(2);",
    ).expect("seed zdb2");
    drop(c2);
    let batch2 = read_zotero_sqlite(&zdb2).expect("read zdb2");
    assert_eq!(batch2.items.len(), 1);
    assert_eq!(batch2.items[0].zotero_key, "KEEP01");
}

#[test]
fn translation_lru_chunking_and_journal_rank_work() {
    let chunks = split_translation_chunks("Sentence one. Sentence two. Sentence three.", 20);
    assert!(chunks.len() >= 2);
    let mut http = MockHttp {
        calls: 0,
        handler: Box::new(|_| HttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: r#"{"translation":"译文结果"}"#.as_bytes().to_vec(),
        }),
    };
    let mut svc = TranslationService::new();
    let req = TranslationRequest {
        provider: TranslationProvider::Google,
        target: TargetLang::Zh,
        text: "Local-first architecture".into(),
        endpoint: String::new(),
        model: String::new(),
        api_key: String::new(),
    };
    let r1 = svc.translate(&mut http, &req).expect("first");
    let r2 = svc.translate(&mut http, &req).expect("cached");
    assert!(!r1.from_cache && r2.from_cache);
    assert_eq!(http.calls, 1);

    let mut rank_http = MockHttp {
        calls: 0,
        handler: Box::new(|_| HttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciUp":"1区","sciUpTop":"Top","sciif":"12.5"}}}}"#.as_bytes().to_vec(),
        }),
    };
    let rank = JournalRankService::query(
        &mut rank_http,
        &JournalQuery {
            provider: JournalRankProvider::EasyScholar,
            journal: "Nature".into(),
            issn: Vec::new(),
            api_key: "secret".into(),
            now_ms: 1234,
        },
    )
    .expect("rank");
    assert_eq!(rank.jcr, "Q1");
    assert_eq!(rank.cas, "1区");
    assert_eq!(rank.imf, Some(12.5));
}

#[test]
fn word_bridge_protocol_zotero_convert_and_single_item_failure_isolation() {
    assert_eq!(WORD_PROTOCOL_VERSION, 3);
    let wire = encode_wire_request("req1", "sess1", "doc.docx", &WordCommand::Ping);
    assert!(wire.starts_with("REQ|"));
    let decoded = decode_wire_response("RES|1|cmVxMQ==|c2VzczE=|MTYuMA==|").expect("res");
    assert!(decoded.ok && decoded.request_id == "req1" && decoded.result == "16.0");

    let zotero_code = r#"ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"c1","citationItems":[{"uris":["http://zotero.org/users/1/items/ZPAP1"]}]}"#;
    let converted = convert_zotero_field_code(zotero_code, |k| (k == "ZPAP1").then(|| "z_ZPAP1".into()))
        .expect("convert");
    assert_eq!(converted.items[0].paper_id, "z_ZPAP1");

    let bib_code = format_bibliography_field_code(&BibliographyFieldPayload {
        version: 1,
        entries: vec!["[1] Ref A".into()],
    })
    .expect("bib code");
    assert_eq!(parse_bibliography_field_code(&bib_code).expect("parse bib").entries, vec!["[1] Ref A"]);

    let good_code = format_citation_field_code(&CitationFieldPayload {
        version: 1,
        zotero_citation_id: None,
        items: vec![CitationItemPayload { paper_id: "z_ZPAP1".into(), ..Default::default() }],
    })
    .expect("good code");
    assert_eq!(parse_citation_field_code(&good_code).expect("parse").items.len(), 1);

    // 构造一个有效文献工作区 + 3 个域（中间一个损坏/缺失，不丢整批）
    let batch = litboard_integrations::ZoteroImportBatch {
        source_library_id: "zotero:1".into(),
        items: vec![litboard_integrations::ZoteroRawItem {
            zotero_key: "ZPAP1".into(),
            item_type: "journalArticle".into(),
            title: "Resilient Word Refresh".into(),
            authors: vec!["Smith, Alice".into()],
            year: Some(2025),
            venue: "Systems".into(),
            ..Default::default()
        }],
    };
    let ws = merge_zotero_into_workspace(&empty_ws(), &batch, 100).workspace;
    let missing_code = format_citation_field_code(&CitationFieldPayload {
        version: 1,
        zotero_citation_id: None,
        items: vec![CitationItemPayload { paper_id: "missing_id".into(), ..Default::default() }],
    })
    .expect("missing");
    let fields = vec![
        DocumentFieldSnapshot { code: good_code.clone(), current_text: "[old1]".into() },
        DocumentFieldSnapshot { code: missing_code, current_text: "[keep-broken]".into() },
        DocumentFieldSnapshot { code: "ADDIN LitBoard.Citation.1 \"not-json\"".into(), current_text: "[keep-corrupt]".into() },
    ];
    let mut bridge = MockWordBridge { last_command: None };
    let report = refresh_document_citations(&mut bridge, "doc.docx", &fields, &ws, CitationStyleKind::Numeric)
        .expect("refresh");
    assert_eq!(report.succeeded, 1);
    assert_eq!(report.failed, 2);
    assert_eq!(report.bibliography.len(), 1);
    assert!(matches!(report.outcomes[0], FieldRefreshOutcome::Updated { ref rendered, .. } if rendered == "[1]"));
    assert!(matches!(report.outcomes[1], FieldRefreshOutcome::Failed { ref fallback_text, .. } if fallback_text == "[keep-broken]"));
    assert!(bridge.last_command.is_some());
}
