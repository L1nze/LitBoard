//! 回归测试：无引号强 ETag 复用、稳态静默跳过附件核验与快照签名回填。

mod common;

use common::ws_with_papers;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{
    FullSyncCommitParams, FullSyncCommitResult, PacingProfile, PortableConfigPayload, SyncError,
    SyncMode, SyncPlanInput, WebDavMethod, WebDavOptions, WebDavRequest, WebDavResponse,
    WebDavTransport, apply_sync_plan, commit_full_sync_to_webdav_with_progress, conditional_put,
    create_sync_plan, load_asset_ledger, read_remote_library, sync_portable_config,
};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::Path, sync::Mutex};

/// 模拟坚果云无引号或混合引号 ETag 及请求审计。
#[derive(Default)]
struct JianguoyunEtagDav {
    dirs: BTreeSet<String>, files: BTreeMap<String, (Vec<u8>, String)>,
    seq: u64, mixed_put_gzip: bool, propfind_size_override: Option<u64>, requests: Vec<WebDavRequest>,
}

impl JianguoyunEtagDav {
    /// 初始化含默认根目录的坚果云模拟服务端。
    fn new(mixed_put_gzip: bool) -> Self {
        let mut s = Self { mixed_put_gzip, ..Default::default() };
        s.dirs.insert("/dav".into());
        s
    }

    /// 构造标准测试 WebDAV 选项。
    fn opts() -> WebDavOptions {
        let folder = "https://dav.example.test/dav/LitBoard".to_owned();
        WebDavOptions {
            file_url: format!("{folder}/litboard-library.json"),
            attachments_url: format!("{folder}/attachments"),
            folder_url: folder, headers: BTreeMap::new(), pacing: PacingProfile::Pro,
        }
    }

    /// 处理条件 PUT 并返回无引号或带代理后缀的 ETag。
    fn handle_put(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        if req.headers.get("If-None-Match").map(String::as_str) == Some("*") && self.files.contains_key(path) {
            return make_resp(412, Vec::new(), None);
        }
        if let Some(m) = req.headers.get("If-Match") && self.files.get(path).map(|(_, e)| e.as_str()) != Some(m.as_str()) {
            return make_resp(412, Vec::new(), None);
        }
        self.seq += 1;
        let raw_etag = format!("UsZ7ybf73r39UXEEPQs5qA{}", self.seq);
        self.files.insert(path.to_owned(), (req.body.clone(), raw_etag.clone()));
        let put_etag = if self.mixed_put_gzip { format!("\"{raw_etag}-gzip\"") } else { raw_etag };
        make_resp(201, Vec::new(), Some(&put_etag))
    }

    /// 生成无引号强版本与长度的 PROPFIND XML。
    fn handle_propfind(&self, dir: &str) -> WebDavResponse {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">"#);
        xml.push_str(&prop_xml(dir, true, "", None));
        for d in &self.dirs {
            if let Some(r) = d.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') {
                xml.push_str(&prop_xml(d, true, "", None));
            }
        }
        for (p, (body, etag)) in &self.files {
            if let Some(r) = p.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') {
                let len = self.propfind_size_override.unwrap_or(body.len() as u64);
                xml.push_str(&prop_xml(p, false, etag, Some(len)));
            }
        }
        xml.push_str("</d:multistatus>");
        make_resp(207, xml.into_bytes(), None)
    }

    /// 处理备份 COPY 并分配无引号强 ETag。
    fn handle_copy(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        let dst = req.headers.get("Destination").map(|u| url_path(u)).unwrap_or_default();
        if let Some((b, _)) = self.files.get(path).cloned() {
            self.seq += 1;
            self.files.insert(dst, (b, format!("UsZ7ybf73r39UXEEPQs5qA{}", self.seq)));
            make_resp(201, Vec::new(), None)
        } else { make_resp(404, Vec::new(), None) }
    }
}

impl WebDavTransport for JianguoyunEtagDav {
    /// 执行并记录每次 WebDAV 请求。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.requests.push(req.clone());
        let path = url_path(&req.url);
        let resp = match req.method {
            WebDavMethod::Get => self.files.get(&path)
                .map_or_else(|| make_resp(404, Vec::new(), None), |(b, e)| make_resp(200, b.clone(), Some(e))),
            WebDavMethod::Head => self.files.get(&path).map_or_else(|| make_resp(404, Vec::new(), None), |(b, e)| {
                let mut r = make_resp(200, Vec::new(), Some(e));
                r.headers.insert("content-length".into(), self.propfind_size_override.unwrap_or(b.len() as u64).to_string());
                r
            }),
            WebDavMethod::Put => self.handle_put(&path, &req),
            WebDavMethod::Propfind => self.handle_propfind(&path),
            WebDavMethod::Mkcol => make_resp(if self.dirs.insert(path) { 201 } else { 405 }, Vec::new(), None),
            WebDavMethod::Copy => self.handle_copy(&path, &req),
            _ => make_resp(204, Vec::new(), None),
        };
        Ok(resp)
    }
}

impl WebDavTransport for &mut JianguoyunEtagDav {
    /// 转发可变引用至坚果云模拟服务。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> { (**self).execute(req) }
}

/// 构造包含 PDF、网页快照目录、截图批注与笔记资产的工作区。
fn full_workspace(root: &Path) -> WorkspaceSnapshot {
    let (pdf, png, snap) = (root.join("doc.pdf"), root.join("shot.png"), root.join("snap-dir"));
    fs::write(&pdf, b"synthetic pdf payload").unwrap();
    fs::write(&png, b"\x89PNG\r\n\x1a\nshot").unwrap();
    fs::create_dir_all(&snap).unwrap();
    fs::write(snap.join("index.html"), b"<html>snap</html>").unwrap();
    let paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p1", "title": "Paper", "updatedAt": 100,
        "attachments": [
            {"id": "a1", "kind": "pdf", "fileName": "doc.pdf", "path": pdf, "addedAt": 100},
            {"id": "s1", "kind": "snapshot", "fileName": "index.html", "path": snap, "addedAt": 100}
        ],
        "pdfAnnotations": [{
            "id": "ann1", "type": "snapshot", "attachmentId": "a1", "imagePath": png,
            "color": "#ff0", "position": {"pageIndex": 0}, "createdAt": 100, "updatedAt": 100
        }]
    })).unwrap();
    let mut ws = ws_with_papers(vec![paper]);
    ws.notes.push(serde_json::from_value(serde_json::json!({
        "id": "n1", "content": "note", "createdAt": 100, "updatedAt": 100,
        "assets": [{"fileName": "shot.png", "path": png, "addedAt": 100}]
    })).unwrap());
    ws
}

/// 生成并提交同步计划，返回结果与进度消息列表。
fn run_sync(
    mut dav: &mut JianguoyunEtagDav, root: &Path, local: WorkspaceSnapshot,
    base: Option<WorkspaceSnapshot>, skip_unchanged: bool, now: u64,
) -> (FullSyncCommitResult, Vec<String>) {
    let opts = JianguoyunEtagDav::opts();
    let remote = read_remote_library(&mut dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput {
        base, local, remote: remote.envelope.to_workspace(),
        mode: SyncMode::Sync, now: now as i64, remote_etag: remote.etag.clone(), pins: BTreeMap::new(),
    });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let params = FullSyncCommitParams {
        opts: &opts, base_url: "https://dav.example.test/dav", relative_folder: "LitBoard",
        config_dir: root, password: "", portable_local: None, sleep_enabled: false,
        now_ms: now, skip_unchanged_assets: skip_unchanged,
    };
    let msgs = Mutex::new(Vec::new());
    let cb = |m: String| msgs.lock().unwrap().push(m);
    let res = commit_full_sync_to_webdav_with_progress(dav, &params, applied, remote.etag.as_deref(), Some(&cb)).unwrap();
    (res, msgs.into_inner().unwrap())
}

/// 验证无引号强 ETag 零 GET 复用及长度不符重核。
#[test]
fn jianguoyun_unquoted_and_mixed_etags_skip_asset_gets() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = JianguoyunEtagDav::new(true);
    let (first, _) = run_sync(&mut dav, root.path(), full_workspace(root.path()), None, false, 100);
    assert_eq!(first.assets.uploaded, 4);
    let ledger = load_asset_ledger(root.path());
    let objects = &ledger.folders[&JianguoyunEtagDav::opts().folder_url].objects;
    assert_eq!(objects.len(), 4);
    assert!(objects.values().all(|o| o.etag.as_deref().is_some_and(|e| e.starts_with("UsZ7ybf"))));
    let start = dav.requests.len();
    let (second, msgs) = run_sync(&mut dav, root.path(), first.applied.local_workspace, Some(first.applied.cloud_workspace), false, 200);
    let asset_gets = dav.requests[start..].iter().filter(|r| r.method == WebDavMethod::Get && r.url.contains("/attachments/")).count();
    assert_eq!((asset_gets, second.assets.uploaded, second.assets.reused, second.assets.verified), (0, 0, 4, 4));
    assert!(msgs.iter().any(|m| m.contains("复用 3 / 核验 0") || m.contains("复用 4 / 核验 0")));
    dav.propfind_size_override = Some(999_999);
    let start_mismatch = dav.requests.len();
    let (rechecked, _) = run_sync(&mut dav, root.path(), second.applied.local_workspace, Some(second.applied.cloud_workspace), false, 300);
    let mismatch_gets = dav.requests[start_mismatch..].iter().filter(|r| r.method == WebDavMethod::Get && r.url.contains("/attachments/")).count();
    assert_eq!((mismatch_gets, rechecked.assets.reused, rechecked.assets.verified), (4, 0, 4));
}

/// 验证无引号强 ETag 原样透传至 If-Match。
#[test]
fn raw_unquoted_etag_passed_verbatim_in_if_match() {
    let mut dav = JianguoyunEtagDav::new(false);
    let opts = JianguoyunEtagDav::opts();
    let mut dirs = BTreeSet::new();
    let cfg1 = PortableConfigPayload { updated_at: 1, translator_model: "m1".into(), ..Default::default() };
    sync_portable_config(&mut dav, &opts, "pw", &cfg1, &mut dirs).unwrap();
    let cfg2 = PortableConfigPayload { updated_at: 2, translator_model: "m2".into(), ..Default::default() };
    sync_portable_config(&mut dav, &opts, "pw", &cfg2, &mut dirs).unwrap();
    let put_if_match = dav.requests.iter().rev()
        .find(|r| r.method == WebDavMethod::Put && r.url.ends_with("litboard-config.enc"))
        .and_then(|r| r.headers.get("If-Match")).cloned().unwrap();
    assert!(put_if_match.starts_with("UsZ7ybf") && !put_if_match.contains('"'));
    conditional_put(&mut dav, &opts.file_url, b"{}".to_vec(), &opts.headers, None, true).unwrap();
    let lib_etag = read_remote_library(&mut dav, &opts).unwrap().etag.unwrap();
    conditional_put(&mut dav, &opts.file_url, b"{}".to_vec(), &opts.headers, Some(&lib_etag), false).unwrap();
}

/// 验证稳态静默跳过附件核验及异常回退。
#[test]
fn steady_state_fast_path_skips_attachments_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = JianguoyunEtagDav::new(false);
    let (first, _) = run_sync(&mut dav, root.path(), full_workspace(root.path()), None, false, 100);
    let (local, base) = (first.applied.local_workspace, first.applied.cloud_workspace);
    let start = dav.requests.len();
    let (fast, _) = run_sync(&mut dav, root.path(), local.clone(), Some(base.clone()), true, 200);
    assert_eq!(dav.requests[start..].iter().filter(|r| r.url.contains("/attachments")).count(), 0);
    assert!(dav.requests[start..].len() <= 3 && fast.assets.reused == 4 && !fast.backup_created);
    let start_manual = dav.requests.len();
    let (manual, _) = run_sync(&mut dav, root.path(), local.clone(), Some(base.clone()), false, 250);
    assert!(dav.requests[start_manual..].iter().any(|r| r.url.contains("/attachments")) && manual.assets.reused == 4);
    assert_fast_path_fallbacks(&mut dav, root.path(), local, base);
}

/// 验证本地修改、新增附件与缺失 PDF 均能安全回退完整核验。
fn assert_fast_path_fallbacks(dav: &mut JianguoyunEtagDav, root: &Path, mut local: WorkspaceSnapshot, mut base: WorkspaceSnapshot) {
    fs::write(&local.papers[0].attachments[0].path, b"edited pdf content longer").unwrap();
    let (edited, _) = run_sync(dav, root, local, Some(base), true, 300);
    assert_eq!(edited.assets.uploaded, 1);
    (local, base) = (edited.applied.local_workspace, edited.applied.cloud_workspace);
    let extra = root.join("extra.pdf");
    fs::write(&extra, b"extra pdf").unwrap();
    local.papers[0].attachments.push(serde_json::from_value(serde_json::json!({
        "id": "a2", "kind": "pdf", "fileName": "extra.pdf", "path": extra, "addedAt": 400
    })).unwrap());
    let (added, _) = run_sync(dav, root, local, Some(base), true, 400);
    assert_eq!(added.assets.uploaded, 1);
    (local, base) = (added.applied.local_workspace, added.applied.cloud_workspace);
    fs::remove_file(&local.papers[0].attachments[0].path).unwrap();
    let (restored, _) = run_sync(dav, root, local, Some(base), true, 500);
    assert_eq!(restored.assets.downloaded, 1);
    assert!(Path::new(&restored.applied.local_workspace.papers[0].attachments[0].path).is_file());
}

/// 验证下载快照回填目录签名，下轮跳过核验且改目录可触发回退。
#[test]
fn downloaded_snapshot_populates_sync_signature_for_fast_path() {
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut dav = JianguoyunEtagDav::new(false);
    let snap = dir_a.path().join("web-snap");
    fs::create_dir_all(&snap).unwrap();
    fs::write(snap.join("index.html"), b"<html>v1</html>").unwrap();
    let ws_a = ws_with_papers(vec![serde_json::from_value(serde_json::json!({
        "id": "p1", "title": "Snap", "updatedAt": 100,
        "attachments": [{"id": "s1", "kind": "snapshot", "fileName": "index.html", "path": snap, "addedAt": 100}]
    })).unwrap()]);
    let _ = run_sync(&mut dav, dir_a.path(), ws_a, None, false, 100);
    let (dl, _) = run_sync(&mut dav, dir_b.path(), ws_with_papers(vec![]), None, false, 200);
    assert!(dl.assets.downloaded == 1 && !dl.applied.local_workspace.papers[0].attachments[0].sync_signature.is_empty());
    let s1 = dav.requests.len();
    let (reused, _) = run_sync(&mut dav, dir_b.path(), dl.applied.local_workspace, Some(dl.applied.cloud_workspace), false, 300);
    assert_eq!((reused.assets.reused, dav.requests[s1..].iter().filter(|r| r.method == WebDavMethod::Get && r.url.contains("/attachments/")).count()), (1, 0));
    let s2 = dav.requests.len();
    let (fast, _) = run_sync(&mut dav, dir_b.path(), reused.applied.local_workspace, Some(reused.applied.cloud_workspace), true, 400);
    assert_eq!((fast.assets.reused, dav.requests[s2..].iter().filter(|r| r.url.contains("/attachments")).count()), (1, 0));
    fs::write(Path::new(&fast.applied.local_workspace.papers[0].attachments[0].path).join("index.html"), b"<html>v2 updated</html>").unwrap();
    let (updated, _) = run_sync(&mut dav, dir_b.path(), fast.applied.local_workspace, Some(fast.applied.cloud_workspace), true, 500);
    assert_eq!(updated.assets.uploaded, 1);
}

/// 构造单条模拟 HTTP 响应。
fn make_resp(status: u16, body: Vec<u8>, etag: Option<&str>) -> WebDavResponse {
    let mut headers = BTreeMap::new();
    if let Some(e) = etag { headers.insert("etag".into(), e.to_owned()); }
    WebDavResponse { status, headers, body }
}

/// 构造含版本与可选长度的 PROPFIND 节点。
fn prop_xml(href: &str, is_dir: bool, etag: &str, size: Option<u64>) -> String {
    let rt = if is_dir { "<d:collection/>" } else { "" };
    let len = size.map(|n| format!("<d:getcontentlength>{n}</d:getcontentlength>")).unwrap_or_default();
    format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{rt}</d:resourcetype><d:getetag>{etag}</d:getetag>{len}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
}

/// 提取 URL 路径部分。
fn url_path(u: &str) -> String {
    u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))
        .and_then(|r| r.find('/').map(|i| &r[i..])).unwrap_or(u).trim_end_matches('/').to_owned()
}
