//! 验证全文位置、详情和 BibTeX 在字节预算下可无损续读。

use super::{Sample, paper, rpc, tool};
use litboard_mcp::{McpServer, SqliteLibraryStore};
use serde_json::{Value, json};

#[test]
/// 同内容位置分页无跳跃或重复。
fn fulltext_position_windows_are_lossless() {
    let sample = Sample::new();
    let ids: Vec<_> = (0..60).map(|n| format!("p{n:02}{}", "文".repeat(180))).collect();
    let hash = "a1".repeat(32);
    for id in &ids {
        sample.insert(paper(id, "main", json!({"fingerprint":hash})), &["target".into(), "target".into()]);
    }
    let (_dir, server) = sample.read();
    let mut cursor = json!({"query":"target", "limit":100});
    let mut positions = Vec::new();
    for requests in 1..=6 {
        let page = tool(&server, "search_fulltext", cursor);
        let hit = &page["hits"][0];
        assert_eq!(page["total"], 1);
        assert_eq!(page["matchedAttachments"], ids.len());
        assert_eq!(hit["locationCount"], ids.len());
        assert_eq!(hit["positionCount"], 2 * ids.len());
        positions.extend(flatten_locations(hit));
        if page["nextOffset"].is_null() {
            assert!(requests > 1);
            assert_eq!(positions, ids.iter().flat_map(|id| [(id.clone(), 1), (id.clone(), 2)]).collect::<Vec<_>>());
            return;
        }
        assert_eq!(page["nextPositionOffset"], positions.len());
        cursor = json!({"query":"target", "cursor":page["nextCursor"], "positionOffset":page["nextPositionOffset"]});
    }
    panic!("全文位置续页未完成");
}

/// 展开本页挂载位置以核对顺序。
fn flatten_locations(hit: &Value) -> Vec<(String, u64)> {
    hit["locations"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|loc| {
            let id = loc["paperId"].as_str().unwrap();
            loc["pages"].as_array().unwrap().iter().map(move |page| (id.to_owned(), page.as_u64().unwrap()))
        })
        .collect()
}

#[test]
/// 长查询保留位置并标识片段预算。
fn fulltext_long_query_preserves_readback_address() {
    let sample = Sample::new();
    let query = "证".repeat(7200);
    sample.insert(paper("long", "main", json!({})), std::slice::from_ref(&query));
    let (_dir, server) = sample.read();
    let result = tool(&server, "search_fulltext", json!({"query":query}));
    assert_eq!(result["query"], query);
    assert_eq!(result["totalIsExact"], true);
    assert_eq!(result["hits"][0]["snippetStatus"], "response_budget");
    assert_eq!(result["hits"][0]["truncated"], true);
    assert_eq!(result["hits"][0]["snippets"], json!([]));
    assert_eq!(result["hits"][0]["locations"], json!([{"paperId":"long","attachmentId":"main","pages":[1]}]));
    assert!(rpc(&server, "search_fulltext", json!({"query":query, "positionOffset":1}))["error"].is_object());
}

#[test]
/// 摘要的预览来源与全文字段可独立读取。
fn preview_status_and_deferred_summary() {
    let sample = Sample::new();
    let title = "文献📖\t\"实验\"\\\n".repeat(3500);
    let authors = vec!["长作者📖".repeat(9000); 5];
    sample.insert(
        json!({"id":"known", "key":"reference", "title":title, "authors":authors,
        "abstract":"采集预览", "sourceMeta":{"abstractPreview":"采集预览","privatePath":"private"}}),
        &[],
    );
    sample.insert(json!({"id":"possible", "abstract":"疑似截断...  "}), &[]);
    sample.insert(json!({"id":"complete", "abstract":"已补全", "sourceMeta":{"abstractPreview":"旧预览"}}), &[]);
    let (_dir, server) = sample.read();
    let summary = tool(&server, "search_papers", json!({"limit":100}));
    assert_eq!(summary["papers"][0]["summaryTruncated"], true);
    assert_eq!(summary["papers"][0]["authors"].as_array().unwrap().len(), 4);
    let next = tool(&server, "search_papers", json!({"cursor":summary["nextCursor"]}));
    assert_eq!(next["papers"].as_array().unwrap().len(), 2);
    let known = tool(&server, "get_paper", json!({"citekey":"REFERENCE"}));
    assert_eq!(known["metadataIssues"], json!(["abstract_preview"]));
    assert!(known["paper"].get("sourceMeta").is_none());
    assert!(known["deferredFields"].as_array().unwrap().contains(&json!("paper.title")));
    assert_eq!(collect_title(&server), title);
    let possible = tool(&server, "get_paper", json!({"id":"possible"}));
    assert_eq!(possible["metadataIssues"], json!(["missing_authors", "possible_abstract_preview"]));
    let complete = tool(&server, "get_paper", json!({"id":"complete"}));
    assert_eq!(complete["metadataIssues"], json!(["missing_authors"]));
}

/// 按文本字符偏移拼回超长标题。
fn collect_title(server: &McpServer<SqliteLibraryStore>) -> String {
    let mut result = String::new();
    let mut offset = json!(0);
    for _ in 0..10 {
        let page = tool(server, "get_paper", json!({"id":"known","field":"paper.title","fromChar":offset}));
        assert_eq!(page["charOffset"], result.encode_utf16().count());
        result.push_str(page["text"].as_str().unwrap());
        offset = page["nextFromChar"].clone();
        if offset.is_null() {
            return result;
        }
        assert_eq!(offset, result.encode_utf16().count());
    }
    panic!("详情续页未完成");
}

#[test]
/// 完整 BibTeX 字段和 Unicode 条目可拼回。
fn bibtex_fields_and_unicode_continuation() {
    let sample = Sample::new();
    let first = json!({"id":"first", "key":"collision", "title":"Other paper"});
    let selected = json!({"id":"collision", "key":"cited", "entryType":"incollection", "bibtexFlavor":"biblatex",
        "title":"题录📖", "creators":[{"creatorType":"editor","family":"Li","given":"Mei","name":""}],
        "date":"2025-02-03", "year":2025, "accessDate":"2026-01-02", "venue":"Proceedings",
        "place":"北京", "series":"Book series", "edition":"2", "language":"zh",
        "abstract":"中📖\"\\\n".repeat(8500), "bibtexExtra":{"note":"A {note}","citekey":"ignored"}});
    sample.insert(first, &[]);
    sample.insert(selected.clone(), &[]);
    let (_dir, server) = sample.read();
    let expected = litboard_mcp::paper_to_bibtex(&serde_json::from_value(selected).unwrap()) + "\n";
    let result = collect_bibtex(&server);
    assert_eq!(result, expected);
    for field in [
        "@incollection{cited,",
        "editor = {Li, Mei}",
        "date = {2025-02-03}",
        "booktitle = {Proceedings}",
        "location = {北京}",
        "series = {Book series}",
        "edition = {2}",
        "language = {zh}",
        "urldate = {2026-01-02}",
        "A \\{note\\}",
    ] {
        assert!(result.contains(field), "字段缺失 {field}");
    }
    assert!(!result.contains("ignored"));
}

/// 重复传原选择并拼回完整 BibTeX。
fn collect_bibtex(server: &McpServer<SqliteLibraryStore>) -> String {
    let mut args = json!({"ids":["collision", "CITED"]});
    let mut result = String::new();
    for n in 0..20 {
        let page = tool(server, "export_bibtex", args.clone());
        assert_eq!(page["total"], 1);
        result.push_str(page["bibtex"].as_str().unwrap());
        if page["complete"] == true {
            assert!(n > 0);
            assert_eq!(page["count"], 1);
            return result;
        }
        assert_eq!(page["nextOffset"], 0);
        assert_eq!(page["nextFromChar"], result.encode_utf16().count());
        args["fromChar"] = page["nextFromChar"].clone();
        args["cursor"] = page["nextCursor"].clone();
    }
    panic!("BibTeX 续页未完成");
}

#[test]
/// 页阅读跨代理对和响应上限仍可续读。
fn read_pages_roundtrips_full_unicode_source() {
    let sample = Sample::new();
    let text = "x".repeat(3499) + "😀" + &"文章\"\\\u{1}".repeat(4500) + "…[截断]";
    let pages = vec![text, "章节".repeat(3400), String::new()];
    let mut volume = paper("p", "a", json!({}));
    volume["attachments"][0]["kind"] = json!("epub");
    sample.insert(volume, &pages);
    let (_dir, server) = sample.read();
    let mut cursor = json!({"paperId":"p", "fromPage":1, "toPage":u64::MAX});
    let mut rebuilt = vec![String::new(); pages.len()];
    for request in 0..20 {
        let result = tool(&server, "read_paper_pages", cursor);
        if request == 0 {
            assert_eq!(result["pages"][0]["nextFromChar"], 3499);
        }
        assert!(!result["pages"].as_array().unwrap().is_empty());
        for page in result["pages"].as_array().unwrap() {
            append_read_page(&mut rebuilt, page);
        }
        cursor = result["next"].clone();
        if cursor.is_null() {
            assert_eq!(rebuilt, pages);
            return;
        }
    }
    panic!("正文续页未完成");
}

/// 仅移除追加的截断标记并校验字符位置。
fn append_read_page(rebuilt: &mut [String], page: &Value) {
    let slot = &mut rebuilt[page["page"].as_u64().unwrap() as usize - 1];
    assert_eq!(page["charOffset"], slot.encode_utf16().count());
    let text = page["text"].as_str().unwrap();
    if page["nextFromChar"].is_null() {
        slot.push_str(text);
    } else {
        slot.push_str(text.strip_suffix("…[截断]").unwrap());
        assert_eq!(page["nextFromChar"], slot.encode_utf16().count());
    }
}
