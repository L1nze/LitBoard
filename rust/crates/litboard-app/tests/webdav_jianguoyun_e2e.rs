//! 真实 `127.0.0.1` 回环 WebDAV 端到端测试：双设备附件/快照同步、重启无冲突三方合并与 503 限流。

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_app::AppState;
use litboard_app::cred_vault::{CRED_ELSEVIER, CRED_RANK_SCIGREAT, cred_translator_key};
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{load_asset_ledger, load_sync_base, sha256_hex};
use litboard_types::AttachmentId;
use litboard_ui::{SettingsAction, UiAction};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 内存态回环坚果云 WebDAV 状态。
struct LoopbackDavState {
    expected_auth: String, dirs: BTreeSet<String>, files: BTreeMap<String, (Vec<u8>, String)>,
    seq: u64, requests: usize, force_503_body: Option<String>,
}

/// 在 `127.0.0.1:0` 启动真实 TCP HTTP/WebDAV 回环测试服务器（严格 Basic Auth 与目录校验）。
fn spawn_loopback_jianguoyun(user: &str, pass: &str) -> (String, Arc<Mutex<LoopbackDavState>>, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
    listener.set_nonblocking(true).expect("nonblocking");
    let (addr, stop) = (listener.local_addr().expect("addr"), Arc::new(AtomicBool::new(false)));
    let state = Arc::new(Mutex::new(LoopbackDavState {
        expected_auth: format!("Basic {}", B64.encode(format!("{user}:{pass}"))),
        dirs: BTreeSet::from(["/dav".into()]), files: BTreeMap::new(), seq: 0, requests: 0, force_503_body: None,
    }));
    let (st_bg, stop_bg) = (Arc::clone(&state), Arc::clone(&stop));
    std::thread::spawn(move || while !stop_bg.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut s, _)) => { let _ = s.set_nonblocking(false); let _ = s.set_read_timeout(Some(Duration::from_secs(5))); handle_http_conn(&mut s, &st_bg); }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    });
    (format!("http://{addr}/dav/"), state, stop)
}
/// 读取单次 HTTP/1.1 请求并回写 WebDAV 响应。
fn handle_http_conn(stream: &mut TcpStream, state: &Arc<Mutex<LoopbackDavState>>) {
    let Some((method, path, headers, body)) = read_http_req(stream) else { return };
    let (status, ctype, etag, resp_body) = dispatch_dav(&method, &path, &headers, &body, state);
    let etag_line = etag.map_or(String::new(), |e| format!("ETag: {e}\r\n"));
    let head = format!("HTTP/1.1 {status} Status\r\nContent-Type: {ctype}\r\n{etag_line}Content-Length: {}\r\nConnection: close\r\n\r\n", resp_body.len());
    let _ = (stream.write_all(head.as_bytes()), stream.write_all(&resp_body), stream.flush());
}

type RawHttpReq = (String, String, BTreeMap<String, String>, Vec<u8>);
/// 解析 HTTP/1.1 请求行、全部请求头与原始二进制请求体。
fn read_http_req(stream: &mut TcpStream) -> Option<RawHttpReq> {
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 { return None; }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break p; }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, path, mut headers) = (first.next()?.to_owned(), first.next()?.to_owned(), BTreeMap::new());
    for line in lines { if let Some((k, v)) = line.split_once(':') { headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned()); } }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len { let n = stream.read(&mut chunk).ok()?; if n == 0 { break; } body.extend_from_slice(&chunk[..n]); }
    body.truncate(len);
    Some((method, path, headers, body))
}

/// 分发 WebDAV 动词并执行鉴权、目录校验与 503 故障注入。
fn dispatch_dav(
    method: &str, raw_path: &str, headers: &BTreeMap<String, String>, body: &[u8],
    state: &Arc<Mutex<LoopbackDavState>>,
) -> (u16, &'static str, Option<String>, Vec<u8>) {
    let mut st = state.lock().expect("lock");
    st.requests += 1;
    if headers.get("authorization").map(String::as_str) != Some(st.expected_auth.as_str()) {
        return (401, "text/plain", None, b"Unauthorized".to_vec());
    }
    if let Some(msg) = st.force_503_body.clone() { return (503, "text/plain", None, msg.into_bytes()); }
    let path = raw_path.trim_end_matches('/').to_owned();
    match method {
        "GET" => st.files.get(&path).map_or((404, "text/plain", None, Vec::new()), |(b, e)| (200, "application/octet-stream", Some(e.clone()), b.clone())),
        "MKCOL" => if !parent_ok(&st.dirs, &path) { (409, "text/plain", None, Vec::new()) } else if st.dirs.insert(path) { (201, "text/plain", None, Vec::new()) } else { (405, "text/plain", None, Vec::new()) },
        "PUT" => handle_loopback_put(&mut st, &path, headers, body),
        "PROPFIND" => handle_loopback_propfind(&st, &path, headers),
        "COPY" => handle_loopback_copy(&mut st, &path, headers),
        "DELETE" => (if st.files.remove(&path).is_some() { 204 } else { 404 }, "text/plain", None, Vec::new()),
        _ => (405, "text/plain", None, Vec::new()),
    }
}

/// 处理回环 `COPY` 请求。
fn handle_loopback_copy(st: &mut LoopbackDavState, path: &str, headers: &BTreeMap<String, String>) -> (u16, &'static str, Option<String>, Vec<u8>) {
    let dst = headers.get("destination").map(|u| strip_origin(u)).unwrap_or_default();
    if let Some((b, _)) = st.files.get(path).cloned() && parent_ok(&st.dirs, &dst) {
        st.seq += 1;
        let et = format!("\"lb-{}\"", st.seq);
        st.files.insert(dst, (b, et));
        (201, "text/plain", None, Vec::new())
    } else { (404, "text/plain", None, Vec::new()) }
}

/// 处理回环 `PUT`：校验父目录与条件头 `If-Match`/`If-None-Match`。
fn handle_loopback_put(st: &mut LoopbackDavState, path: &str, headers: &BTreeMap<String, String>, body: &[u8]) -> (u16, &'static str, Option<String>, Vec<u8>) {
    if !parent_ok(&st.dirs, path) { return (409, "text/plain", None, Vec::new()); }
    if headers.get("if-none-match").map(String::as_str) == Some("*") && st.files.contains_key(path) { return (412, "text/plain", None, Vec::new()); }
    if let Some(et) = headers.get("if-match") && st.files.get(path).map(|(_, e)| e.as_str()) != Some(et.as_str()) { return (412, "text/plain", None, Vec::new()); }
    st.seq += 1;
    let etag = format!("\"lb-{}\"", st.seq);
    st.files.insert(path.to_owned(), (body.to_vec(), etag.clone()));
    (201, "text/plain", Some(etag), Vec::new())
}

/// 处理回环 `PROPFIND`（Depth 0/1，无尾斜杠 `<d:collection/>`）。
fn handle_loopback_propfind(st: &LoopbackDavState, path: &str, headers: &BTreeMap<String, String>) -> (u16, &'static str, Option<String>, Vec<u8>) {
    if !st.dirs.contains(path) { return (404, "text/plain", None, Vec::new()); }
    let (depth0, prefix) = (headers.get("depth").map(String::as_str) == Some("0"), format!("{path}/"));
    let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">"#);
    xml.push_str(&dav_entry(path, true, ""));
    if !depth0 {
        for d in &st.dirs { if let Some(r) = d.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') { xml.push_str(&dav_entry(d, true, "")); } }
        for (p, (_, e)) in &st.files { if let Some(r) = p.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') { xml.push_str(&dav_entry(p, false, e)); } }
    }
    xml.push_str("</d:multistatus>");
    (207, "application/xml; charset=utf-8", None, xml.into_bytes())
}

/// 配置隔离 `AppState` 连接本地回环 WebDAV 服务端。
fn configure_webdav(state: &mut AppState, url: &str, user: &str, pass: &str, folder: &str) {
    state.view.settings.webdav_url = url.into();
    state.view.settings.webdav_user = user.into();
    state.view.settings.webdav_password_draft = pass.into();
    state.view.settings.webdav_folder = folder.into();
    state.view.settings.webdav_pacing = "free".into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
}

/// 为设备 A 写入含真实二进制 PDF 与目录快照的 2 篇文献。
fn seed_device_a_library(cfg: &Path, lib: &Path) -> (Vec<u8>, Vec<u8>) {
    let (pdf_path, snap_dir) = (cfg.join("src_a.pdf"), cfg.join("src_snap"));
    fs::create_dir_all(&snap_dir).expect("snap");
    let pdf: Vec<u8> = (0..32_000u32).map(|i| ((i * 17 + 3) & 0xff) as u8).collect();
    let html = b"<!doctype html><title>Saved</title><p>Hello Jianguoyun</p>".to_vec();
    fs::write(&pdf_path, &pdf).unwrap();
    fs::write(snap_dir.join("index.html"), &html).unwrap();
    let mut p1: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p1", "title": "Alpha Paper", "updatedAt": 100})).unwrap();
    p1.attachments.push(make_att("att_pdf", "pdf", "alpha.pdf", &pdf_path));
    let mut p2: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p2", "title": "Beta Snapshot", "updatedAt": 100})).unwrap();
    p2.attachments.push(make_att("att_snap", "snapshot", "index.html", &snap_dir));
    let ws = WorkspaceSnapshot { papers: vec![p1, p2], notes: vec![], folders: vec![], saved_searches: vec![], tag_colors: BTreeMap::new(), tag_color_records: vec![] };
    WorkspaceService::open(cfg, lib).expect("svc").replace_all(ws).expect("seed");
    (pdf, html)
}

/// 验证设备 A 登录探测（错密码 401 / 新建子目录提示）与首次完整同步。
fn verify_device_a_login_and_sync(dav_url: &str, cfg_a: &Path, lib_a: &Path, wait: Duration) {
    let mut dev_a = AppState::open_library(cfg_a, lib_a).expect("open a");
    configure_webdav(&mut dev_a, dav_url, "tester@jgy.local", "bad-pw", "LitBoard-Rust-Test");
    dev_a.dispatch(UiAction::Settings(SettingsAction::TestWebDav));
    dev_a.wait_for_background_jobs(wait);
    assert!(dev_a.view.settings.webdav_test_status.contains("401"));
    configure_webdav(&mut dev_a, dav_url, "tester@jgy.local", "app-secret-pw", "LitBoard-Rust-Test");
    dev_a.view.settings.translator_provider = "deepseek".into();
    dev_a.view.settings.translator_key_draft = "sk-device-a-trans".into();
    dev_a.view.settings.rank_key_draft = "sg-device-a".into();
    dev_a.dispatch(UiAction::Settings(SettingsAction::TestWebDav));
    dev_a.wait_for_background_jobs(wait);
    assert!(dev_a.view.settings.webdav_test_status.contains("目标子目录将在首次同步时自动创建"));
    dev_a.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    dev_a.wait_for_background_jobs(wait);
    assert!(dev_a.view.sync_status.contains("云同步完成"), "got: {}", dev_a.view.settings.remote_status);
    assert!(cfg_a.join("sync-base.json").exists() && cfg_a.join("sync-pins.json").exists() && cfg_a.join("sync-asset-ledger.json").exists());
}

/// 验证设备 B 空库拉取文献、精确还原二进制 PDF/快照目录并保留本机密钥。
fn verify_device_b_sync_and_keys(dav_url: &str, cfg_b: &Path, lib_b: &Path, pdf: &[u8], html: &[u8], wait: Duration) {
    let mut dev_b = AppState::open_library(cfg_b, lib_b).expect("open b");
    configure_webdav(&mut dev_b, dav_url, "tester@jgy.local", "app-secret-pw", "LitBoard-Rust-Test");
    dev_b.view.settings.elsevier_key_draft = "els-device-b-keep".into();
    dev_b.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    dev_b.wait_for_background_jobs(wait);
    assert_eq!(dev_b.view.visible_papers.len(), 2);
    assert_eq!(dev_b.credentials.get(&cred_translator_key("deepseek")).unwrap().as_deref(), Some("sk-device-a-trans"));
    assert_eq!(dev_b.credentials.get(CRED_RANK_SCIGREAT).unwrap().as_deref(), Some("sg-device-a"));
    assert_eq!(dev_b.credentials.get(CRED_ELSEVIER).unwrap().as_deref(), Some("els-device-b-keep"));
    drop(dev_b);
    let ws = WorkspaceService::open(cfg_b, lib_b).expect("disk b").workspace().clone();
    let b_p1 = ws.papers.iter().find(|p| p.id.as_str() == "p1").unwrap();
    let b_p2 = ws.papers.iter().find(|p| p.id.as_str() == "p2").unwrap();
    assert_eq!(sha256_hex(&fs::read(&b_p1.attachments[0].path).unwrap()), sha256_hex(pdf));
    assert_eq!(fs::read(Path::new(&b_p2.attachments[0].path).join("index.html")).unwrap(), html);
}

/// 验证重启后从磁盘加载 `sync-base.json` 实现双设备不同文献编辑零假冲突合并。
fn verify_restart_three_way_merge(
    dav_state: &Arc<Mutex<LoopbackDavState>>, cfg_a: &Path, lib_a: &Path, cfg_b: &Path, lib_b: &Path, wait: Duration,
) {
    assert!(load_sync_base(cfg_a).is_some() && load_sync_base(cfg_b).is_some());
    edit_paper_title_on_disk(cfg_a, lib_a, "p1", "Alpha Edited On A", 2000);
    let mut dev_a2 = AppState::open_library(cfg_a, lib_a).expect("reopen a");
    dev_a2.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    dev_a2.wait_for_background_jobs(wait);
    assert!(dev_a2.view.sync_status.contains("云同步完成"));
    assert!(dav_state.lock().unwrap().files.keys().any(|k| k.contains("/backups/library-")));
    edit_paper_title_on_disk(cfg_b, lib_b, "p2", "Beta Edited On B", 2100);
    let mut dev_b2 = AppState::open_library(cfg_b, lib_b).expect("reopen b");
    dev_b2.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    dev_b2.wait_for_background_jobs(wait);
    assert!(!dev_b2.view.sync_dialogs.remote_plan_open);
    drop((dev_a2, dev_b2));
    let merged = WorkspaceService::open(cfg_b, lib_b).expect("merged b").workspace().clone();
    assert_eq!(merged.papers.iter().find(|p| p.id.as_str() == "p1").unwrap().title, "Alpha Edited On A");
    assert_eq!(merged.papers.iter().find(|p| p.id.as_str() == "p2").unwrap().title, "Beta Edited On B");
}

/// 验证 127.0.0.1 回环坚果云端到端：双设备 PDF/快照/密钥同步与重启三方无冲突合并。
#[test]
fn loopback_jianguoyun_full_device_a_to_device_b_and_restart_merge() {
    let (dav_url, dav_state, stop) = spawn_loopback_jianguoyun("tester@jgy.local", "app-secret-pw");
    let root = unique_temp_dir("litboard-jgy-e2e");
    let (cfg_a, lib_a, cfg_b, lib_b) = (root.join("a/cfg"), root.join("a/lib"), root.join("b/cfg"), root.join("b/lib"));
    let (pdf, html) = seed_device_a_library(&cfg_a, &lib_a);
    let wait = Duration::from_secs(10);
    verify_device_a_login_and_sync(&dav_url, &cfg_a, &lib_a, wait);
    verify_device_b_sync_and_keys(&dav_url, &cfg_b, &lib_b, &pdf, &html, wait);
    verify_restart_three_way_merge(&dav_state, &cfg_a, &lib_a, &cfg_b, &lib_b, wait);
    stop.store(true, Ordering::Relaxed);
    let _ = fs::remove_dir_all(&root);
}

/// 验证 503 维护期不锁仓、503 限流持久化 `resume_at` 且重启后零请求快速拦阻。
#[test]
fn loopback_jianguoyun_503_rate_limit_persists_and_blocks_retry() {
    let (dav_url, dav_state, stop) = spawn_loopback_jianguoyun("u", "p");
    let root = unique_temp_dir("litboard-jgy-503");
    let (cfg, lib, wait) = (root.join("cfg"), root.join("lib"), Duration::from_secs(5));
    let mut state = AppState::open_library(&cfg, &lib).expect("open");
    configure_webdav(&mut state, &dav_url, "u", "p", "LitBoard-Rust-Test");
    let folder_key = format!("{dav_url}LitBoard-Rust-Test");
    dav_state.lock().unwrap().force_503_body = Some("Maintenance Window".into());
    state.dispatch(UiAction::Settings(SettingsAction::InspectRemote));
    state.wait_for_background_jobs(wait);
    assert!(state.view.settings.remote_status.contains("503"));
    assert_eq!(load_asset_ledger(&cfg).folders.get(&folder_key).map_or(0, |b| b.pacing.resume_at), 0);
    dav_state.lock().unwrap().force_503_body = Some("Too Many Requests (BlockedTemporarily)".into());
    state.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    state.wait_for_background_jobs(wait);
    assert!(state.view.settings.remote_status.contains("限流"));
    assert!(load_asset_ledger(&cfg).folders.get(&folder_key).is_some_and(|b| b.pacing.resume_at > 0));
    drop(state);
    let reqs_before = dav_state.lock().unwrap().requests;
    let mut reopened = AppState::open_library(&cfg, &lib).expect("reopen");
    reopened.dispatch(UiAction::Settings(SettingsAction::InspectRemote));
    reopened.wait_for_background_jobs(wait);
    assert!(reopened.view.settings.remote_status.contains("限流") && dav_state.lock().unwrap().requests == reqs_before);
    stop.store(true, Ordering::Relaxed);
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

/// 构造待上传本地附件快照。
fn make_att(id: &str, kind: &str, name: &str, path: &Path) -> AttachmentSnapshot {
    AttachmentSnapshot {
        id: AttachmentId::new(id).unwrap(), kind: kind.into(), file_name: name.into(), path: path.to_string_lossy().into_owned(),
        fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(), source_library_id: String::new(),
        zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 100,
    }
}
/// 在本地 SQLite 中更新单篇文献标题与时间戳以模拟跨设备编辑。
fn edit_paper_title_on_disk(cfg: &Path, lib: &Path, id: &str, title: &str, updated_at: i64) {
    let mut svc = WorkspaceService::open(cfg, lib).expect("open edit");
    let mut ws = svc.workspace().clone();
    let p = ws.papers.iter_mut().find(|p| p.id.as_str() == id).expect("paper");
    (p.title, p.updated_at) = (title.into(), updated_at);
    svc.replace_all(ws).expect("save edit");
}
/// 创建隔离临时测试目录（绝不触碰真实用户目录）。
fn unique_temp_dir(prefix: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{stamp}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}
/// 校验父目录是否存在。
fn parent_ok(dirs: &BTreeSet<String>, path: &str) -> bool { path.rsplit_once('/').is_some_and(|(p, _)| p.is_empty() || dirs.contains(p)) }
/// 剥离 URL 协议主机仅留规范路径。
fn strip_origin(u: &str) -> String { u.strip_prefix("http://").or_else(|| u.strip_prefix("https://")).and_then(|r| r.find('/').map(|i| &r[i..])).unwrap_or(u).trim_end_matches('/').to_owned() }
/// 拼装单条 PROPFIND XML 响应节点。
fn dav_entry(href: &str, is_dir: bool, etag: &str) -> String {
    format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{}</d:resourcetype><d:getetag>{etag}</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>", if is_dir { "<d:collection/>" } else { "" })
}
