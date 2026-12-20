//! `litboard-research` 真实联网多源发现、去重合并、调研库 FTS 检索与引文图构建回环测试。

use litboard_net::{CancelToken, LiveHttpClient};
use litboard_research::{
    DiscoveryQuery, DiscoverySource, GraphBuildOptions, LiveDiscoveryClient, SharedResearchDb,
    WorkQuery, build_citation_graph,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

/// 启动本机回环模拟多源学术 API 测试服务器。
fn spawn_research_mock(expected_reqs: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        for _ in 0..expected_reqs {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let path = read_http_path(&mut stream);
            let payload = route_mock_response(&path).to_string();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            let _ = stream.write_all(http.as_bytes());
        }
    });
    (base, handle)
}

/// 读取请求路径并排空请求头。
fn read_http_path(stream: &mut TcpStream) -> String {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut len = 0usize;
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = rest.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" { break; }
        line.clear();
    }
    if len > 0 {
        let mut buf = vec![0u8; len];
        let _ = reader.read_exact(&mut buf);
    }
    path
}

/// 按路径返回模拟 OpenAlex / CrossRef / Semantic Scholar JSON。
fn route_mock_response(path: &str) -> Value {
    if path.starts_with("/oa/works") {
        json!({
            "results": [{
                "id": "https://openalex.org/W1001",
                "doi": "https://doi.org/10.1000/rust-graph",
                "title": "Pure Rust Citation Graph Rendering",
                "publication_year": 2025,
                "cited_by_count": 42,
                "referenced_works": ["https://openalex.org/W1002"],
                "abstract_inverted_index": { "Pure": [0], "Rust": [1], "graph": [2] },
                "primary_location": { "source": { "display_name": "SIGGRAPH" } }
            }]
        })
    } else if path.starts_with("/cr/works") {
        json!({
            "message": { "items": [{
                "DOI": "10.1000/rust-graph",
                "title": ["Pure Rust Citation Graph Rendering"],
                "issued": { "date-parts": [[2025]] },
                "is-referenced-by-count": 40
            }] }
        })
    } else {
        json!({
            "data": [{
                "paperId": "s2_abc",
                "title": "Local SQLite FTS5 Search for Literature",
                "year": 2024,
                "venue": "ACL",
                "citationCount": 25,
                "abstract": "Fast FTS5 search over local SQLite literature records.",
                "externalIds": { "DOI": "10.1000/fts-lit" }
            }]
        })
    }
}

#[test]
fn live_discovery_merges_three_sources_and_queries_research_db() {
    let (base, handle) = spawn_research_mock(3);
    let http = Arc::new(LiveHttpClient::for_llm());
    let disc = LiveDiscoveryClient::new(http)
        .with_endpoints(format!("{base}/oa"), format!("{base}/cr"), format!("{base}/s2"));
    let cancel = CancelToken::new();

    let report = disc.search(&DiscoveryQuery {
        query: "rust graph".into(),
        sources: vec![DiscoverySource::OpenAlex, DiscoverySource::Crossref, DiscoverySource::SemanticScholar],
        per_source: 5, year_from: Some(2023), year_to: Some(2026),
    }, &cancel).expect("discovery search");
    assert_eq!(report.statuses.len(), 3);
    assert_eq!(report.candidates.len(), 2, "duplicate DOI across OA and CrossRef must merge");
    assert_eq!(report.candidates[0].found_in.len(), 2);

    let db = SharedResearchDb::open_in_memory().expect("db");
    let works: Vec<_> = report.candidates.into_iter().map(|c| c.work).collect();
    db.with_db_mut(|d| d.upsert_works(&works)).expect("upsert");

    let qres = db.with_db(|d| d.query_works(&WorkQuery { q: "Citation".into(), limit: 10, ..Default::default() })).expect("fts");
    assert_eq!(qres.works.len(), 1);
    let by_id: HashMap<_, _> = works.into_iter().map(|w| (w.id.clone(), w)).collect();
    let g = build_citation_graph(&["W1001".into()], &by_id, GraphBuildOptions::default());
    assert_eq!(g.nodes.len(), 1);
    let _ = handle.join();
}
