//! `litboard-bridge` 真实 loopback `127.0.0.1:0` 端到端 HTTP 集成测试。

use litboard_bridge::{
    BridgeConfig, BridgeServer, MemoryBridgeBackend, constant_time_eq,
};
use litboard_protocol::FolderSnapshot;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;

struct RawHttpReply {
    status: u16,
    headers: String,
    body: String,
}

fn send_raw_http(addr: SocketAddr, request: &[u8]) -> RawHttpReply {
    let mut stream = TcpStream::connect(addr).expect("connect loopback");
    stream.write_all(request).expect("write req");
    stream.flush().expect("flush");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).expect("read resp");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("http split");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("status");
    RawHttpReply { status, headers: head.to_owned(), body: body.to_owned() }
}

fn http_req(
    method: &str,
    path: &str,
    host: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Vec<u8> {
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\n");
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut bytes = req.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn loopback_server_enforces_host_origin_token_and_handles_full_workflow() {
    assert!(constant_time_eq(b"secret-token", b"secret-token"));
    assert!(!constant_time_eq(b"secret-token", b"secret-tokeX"));
    assert!(!constant_time_eq(b"short", b"longer"));

    let temp = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(MemoryBridgeBackend::new().with_download_dir(temp.path().to_path_buf()));
    backend.seed_folders(
        vec![
            FolderSnapshot { id: "f1".into(), name: "Root".into(), parent_id: String::new(), sort_index: 0, updated_at: 1, deleted_at: None },
            FolderSnapshot { id: "f2".into(), name: "Child".into(), parent_id: "f1".into(), sort_index: 0, updated_at: 2, deleted_at: None },
        ],
        "f2",
    );
    let token = "litboard-fixed-secret-token-2026";
    let server = BridgeServer::start(BridgeConfig::new(0, token), backend.clone()).expect("start");
    let addr = server.local_addr();
    assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    let host = format!("127.0.0.1:{}", addr.port());

    // 1. 健康检查（无需 token）
    let ping = send_raw_http(addr, &http_req("GET", "/ping", &host, &[], b""));
    assert_eq!(ping.status, 200);
    let ping_json: Value = serde_json::from_str(&ping.body).expect("ping json");
    assert_eq!(ping_json["ok"], true);
    assert_eq!(ping_json["app"], "LitBoard");

    // 2. DNS Rebinding 防护：拒绝非法 Host
    let rebind = send_raw_http(addr, &http_req("GET", "/ping", "evil.example.com", &[], b""));
    assert_eq!(rebind.status, 403);

    // 3. 跨站网页 Origin 拒绝；合法浏览器扩展 Origin 放行并反射 CORS
    let web_origin = send_raw_http(
        addr,
        &http_req("GET", "/ping", &host, &[("Origin", "https://evil.example.com")], b""),
    );
    assert_eq!(web_origin.status, 403);
    let ext_origin = "chrome-extension://abcdefghijklmnop";
    let ext_ping = send_raw_http(
        addr,
        &http_req("GET", "/ping", &host, &[("Origin", ext_origin)], b""),
    );
    assert_eq!(ext_ping.status, 200);
    assert!(ext_ping.headers.contains(&format!("Access-Control-Allow-Origin: {ext_origin}")));

    // 4. 鉴权失败（缺失或错误令牌 -> 401）
    let unauth = send_raw_http(addr, &http_req("GET", "/folders", &host, &[], b""));
    assert_eq!(unauth.status, 401);
    let wrong_tok = send_raw_http(
        addr,
        &http_req("GET", "/folders", &host, &[("X-LitBoard-Token", "wrong")], b""),
    );
    assert_eq!(wrong_tok.status, 401);

    // 5. Bearer 鉴权获取文件夹树
    let auth_bearer = format!("Bearer {token}");
    let folders_reply = send_raw_http(
        addr,
        &http_req("GET", "/folders", &host, &[("Authorization", &auth_bearer)], b""),
    );
    assert_eq!(folders_reply.status, 200);
    let folders_json: Value = serde_json::from_str(&folders_reply.body).expect("folders");
    assert_eq!(folders_json["currentFolderId"], "f2");
    assert_eq!(folders_json["folders"].as_array().map(Vec::len), Some(2));

    // 6. 查重（未命中）→ 收藏保存 → 再次查重（命中）→ 重复保存（duplicated=true）
    let check1 = send_raw_http(
        addr,
        &http_req("GET", "/check?doi=10.1000/bridge.1", &host, &[("X-LitBoard-Token", token)], b""),
    );
    assert_eq!(serde_json::from_str::<Value>(&check1.body).expect("c1")["exists"], false);

    let save_body = serde_json::to_vec(&json!({
        "doi": "https://doi.org/10.1000/bridge.1",
        "title": "Bridge Integration Paper",
        "authors": ["Lin, Ze"],
        "year": 2026,
        "folderId": "f2"
    }))
    .expect("save body");
    let save1 = send_raw_http(
        addr,
        &http_req("POST", "/save", &host, &[("X-LitBoard-Token", token), ("Content-Type", "application/json")], &save_body),
    );
    assert_eq!(save1.status, 200);
    let save1_json: Value = serde_json::from_str(&save1.body).expect("s1");
    assert_eq!(save1_json["ok"], true);
    assert_eq!(save1_json["duplicated"], false);
    let paper_id = save1_json["id"].as_str().expect("id").to_owned();

    let check2 = send_raw_http(
        addr,
        &http_req("GET", "/check?doi=10.1000/bridge.1", &host, &[("Authorization", &auth_bearer)], b""),
    );
    let check2_json: Value = serde_json::from_str(&check2.body).expect("c2");
    assert_eq!(check2_json["exists"], true);
    assert_eq!(check2_json["matchedBy"], "doi");

    let save2 = send_raw_http(
        addr,
        &http_req("POST", "/save", &host, &[("X-LitBoard-Token", token), ("Content-Type", "application/json")], &save_body),
    );
    assert_eq!(serde_json::from_str::<Value>(&save2.body).expect("s2")["duplicated"], true);

    // 7. 附加原始 PDF（application/pdf）与非法 PDF 拒绝
    let bad_pdf = send_raw_http(
        addr,
        &http_req(
            "POST",
            &format!("/attach-pdf?paperId={paper_id}&fileName=bad.pdf"),
            &host,
            &[("X-LitBoard-Token", token), ("Content-Type", "application/pdf")],
            b"not a pdf",
        ),
    );
    assert_eq!(serde_json::from_str::<Value>(&bad_pdf.body).expect("bad")["attached"], false);

    let good_pdf = send_raw_http(
        addr,
        &http_req(
            "POST",
            &format!("/attach-pdf?paperId={paper_id}&fileName=paper.pdf"),
            &host,
            &[("X-LitBoard-Token", token), ("Content-Type", "application/pdf")],
            b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF",
        ),
    );
    assert_eq!(serde_json::from_str::<Value>(&good_pdf.body).expect("good")["attached"], true);
    assert!(std::path::Path::new(&backend.papers()[0].pdf_path).exists());

    // 8. 非法 Content-Length 必须返回 400 Bad Request
    let bad_cl = send_raw_http(
        addr,
        format!("POST /save HTTP/1.1\r\nHost: {host}\r\nX-LitBoard-Token: {token}\r\nContent-Length: not-a-number\r\n\r\n").as_bytes(),
    );
    assert_eq!(bad_cl.status, 400);

    // 9. 非法 Base64 填充必须被拒绝
    assert!(litboard_bridge::decode_base64_pdf("AA=X").is_err());
    assert!(litboard_bridge::decode_base64_pdf("AA==AAAA").is_err());

    server.stop();
}
