//! 回归测试：静默自动同步的增量脏集核验（纯题录编辑零探测、单脏目录探测与缺 ETag 回退）。

mod common;

use common::ws_with_papers;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{
    FullSyncCommitParams, FullSyncCommitResult, PacingProfile, SyncError, SyncMode, SyncPlanInput,
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavResponse, WebDavTransport, apply_sync_plan,
    commit_full_sync_to_webdav, create_sync_plan, load_asset_ledger, read_remote_library,
    save_asset_ledger,
};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::Path};

/// 模拟坚果云无引号强 ETag 并记录全部 WebDAV 请求。
#[derive(Default)]
struct DirtyAuditDav {
    dirs: BTreeSet<String>,
    files: BTreeMap<String, (Vec<u8>, String)>,
    seq: u64,
    requests: Vec<WebDavRequest>,
}

impl DirtyAuditDav {
    /// 初始化含根目录的模拟服务端。
    fn new() -> Self {
        let mut s = Self::default();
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

    /// 处理条件 PUT 并返回无引号强 ETag。
    fn handle_put(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        if req.headers.get("If-None-Match").map(String::as_str) == Some("*") && self.files.contains_key(path) {
            return make_resp(412, Vec::new(), None);
        }
        if let Some(m) = req.headers.get("If-Match") && self.files.get(path).map(|(_, e)| e.as_str()) != Some(m.as_str()) {
            return make_resp(412, Vec::new(), None);
        }
        self.seq += 1;
        let etag = format!("JgyStrongEtag{}", self.seq);
        self.files.insert(path.to_owned(), (req.body.clone(), etag.clone()));
        make_resp(201, Vec::new(), Some(&etag))
    }

    /// 生成目录直属子项的 PROPFIND XML。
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
                xml.push_str(&prop_xml(p, false, etag, Some(body.len() as u64)));
            }
        }
        xml.push_str("</d:multistatus>");
        make_resp(207, xml.into_bytes(), None)
    }

    /// 处理备份 COPY 请求。
    fn handle_copy(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        let dst = req.headers.get("Destination").map(|u| url_path(u)).unwrap_or_default();
        if let Some((b, _)) = self.files.get(path).cloned() {
            self.seq += 1;
            self.files.insert(dst, (b, format!("JgyStrongEtag{}", self.seq)));
            make_resp(201, Vec::new(), None)
        } else { make_resp(404, Vec::new(), None) }
    }
}

impl WebDavTransport for &mut DirtyAuditDav {
    /// 执行并记录每次 WebDAV 请求。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.requests.push(req.clone());
        let path = url_path(&req.url);
        let resp = match req.method {
            WebDavMethod::Get => self.files.get(&path)
                .map_or_else(|| make_resp(404, Vec::new(), None), |(b, e)| make_resp(200, b.clone(), Some(e))),
            WebDavMethod::Head => self.files.get(&path).map_or_else(|| make_resp(404, Vec::new(), None), |(b, e)| {
                let mut r = make_resp(200, Vec::new(), Some(e));
                r.headers.insert("content-length".into(), b.len().to_string());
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

/// 构造含多子目录附件、截图批注、笔记资产与待删文献的工作区。
fn multi_dir_workspace(root: &Path) -> WorkspaceSnapshot {
    let files = [("p1.pdf", b"root pdf p1".as_slice()), ("att2.pdf", b"sub pdf p1 att2"),
        ("att3.pdf", b"sub pdf p2 att3"), ("s1.png", b"\x89PNG\r\n\x1a\ns1"), ("img.png", b"\x89PNG\r\n\x1a\nimg")];
    let p: Vec<_> = files.iter().map(|(n, b)| { let f = root.join(n); fs::write(&f, b).unwrap(); f }).collect();
    let p1: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p1", "title": "Paper 1", "tags": ["t1"], "updatedAt": 100,
        "attachments": [
            {"id": "a1", "kind": "pdf", "fileName": "p1.pdf", "path": p[0], "addedAt": 100},
            {"id": "att2", "kind": "pdf", "fileName": "att2.pdf", "path": p[1], "addedAt": 100}
        ],
        "pdfAnnotations": [{"id": "s1", "type": "snapshot", "attachmentId": "a1", "imagePath": p[3],
            "color": "#ff0", "position": {"pageIndex": 0}, "createdAt": 100, "updatedAt": 100}]
    })).unwrap();
    let p2: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p2", "title": "Paper 2", "updatedAt": 100,
        "attachments": [{"id": "att3", "kind": "file", "fileName": "att3.pdf", "path": p[2], "addedAt": 100}]
    })).unwrap();
    let p3: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": "p3", "title": "Paper To Delete", "updatedAt": 100
    })).unwrap();
    let mut ws = ws_with_papers(vec![p1, p2, p3]);
    ws.notes.push(serde_json::from_value(serde_json::json!({
        "id": "n1", "content": "note", "createdAt": 100, "updatedAt": 100,
        "assets": [{"fileName": "img.png", "path": p[4], "addedAt": 100}]
    })).unwrap());
    ws
}

/// 生成并提交同步计划。
fn run_sync(
    mut dav: &mut DirtyAuditDav, root: &Path, local: WorkspaceSnapshot,
    base: Option<WorkspaceSnapshot>, skip_unchanged: bool, now: u64,
) -> FullSyncCommitResult {
    let opts = DirtyAuditDav::opts();
    let remote = read_remote_library(&mut dav, &opts).unwrap();
    let plan = create_sync_plan(&SyncPlanInput {
        base, local, remote: remote.envelope.to_workspace(), mode: SyncMode::Sync,
        now: now as i64, remote_etag: remote.etag.clone(), pins: BTreeMap::new(),
    });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let params = FullSyncCommitParams {
        opts: &opts, base_url: "https://dav.example.test/dav", relative_folder: "LitBoard",
        config_dir: root, password: "", portable_local: None, sleep_enabled: false,
        now_ms: now, skip_unchanged_assets: skip_unchanged,
    };
    commit_full_sync_to_webdav(dav, &params, applied, remote.etag.as_deref()).unwrap()
}

/// 提取指定起点之后的全部附件路径请求。
fn attachment_urls(dav: &DirtyAuditDav, start: usize) -> Vec<String> {
    dav.requests[start..].iter().filter(|r| r.url.contains("/attachments")).map(|r| r.url.clone()).collect()
}

/// 验证纯题录编辑与软删在静默同步下零附件探测且正确写库。
#[test]
fn metadata_edit_and_soft_delete_skip_all_attachment_probes() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = DirtyAuditDav::new();
    let first = run_sync(&mut dav, root.path(), multi_dir_workspace(root.path()), None, false, 100);
    assert_eq!(first.assets.uploaded, 5);
    let ledger = load_asset_ledger(root.path());
    let objs = &ledger.folders[&DirtyAuditDav::opts().folder_url].objects;
    assert!(objs.values().all(|o| o.local_sig.is_some() && o.etag.is_some()));
    let (mut local, base) = (first.applied.local_workspace, first.applied.cloud_workspace);
    local.papers[0].title = "Paper 1 Edited".into();
    local.papers[0].tags.push("phase2a".into());
    local.papers[0].updated_at = 200;
    local.papers[2].deleted_at = Some(200);
    local.papers[2].updated_at = 200;
    let start = dav.requests.len();
    let silent = run_sync(&mut dav, root.path(), local, Some(base), true, 200);
    assert!(attachment_urls(&dav, start).is_empty());
    assert_eq!((silent.assets.reused, silent.assets.verified, silent.assets.uploaded), (5, 5, 0));
    let remote = read_remote_library(&mut &mut dav, &DirtyAuditDav::opts()).unwrap();
    assert_eq!(remote.envelope.papers[0].title, "Paper 1 Edited");
    assert!(remote.envelope.papers[0].tags.contains(&"phase2a".to_owned()));
    assert_eq!(remote.envelope.papers[2].deleted_at, Some(200));
}

/// 验证新增单个附件与修改单个附件时仅探测对应脏对象，其余洁净目录零请求。
#[test]
fn dirty_new_and_modified_assets_probe_only_dirty_paths() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = DirtyAuditDav::new();
    let first = run_sync(&mut dav, root.path(), multi_dir_workspace(root.path()), None, false, 100);
    let (mut local, mut base) = (first.applied.local_workspace, first.applied.cloud_workspace);
    let extra = root.path().join("extra.pdf");
    fs::write(&extra, b"brand new pdf in p_new").unwrap();
    local.papers.push(serde_json::from_value(serde_json::json!({
        "id": "p_new", "title": "New Paper", "updatedAt": 200,
        "attachments": [{"id": "extra", "kind": "file", "fileName": "extra.pdf", "path": extra, "addedAt": 200}]
    })).unwrap());
    let s1 = dav.requests.len();
    let added = run_sync(&mut dav, root.path(), local, Some(base), true, 200);
    let urls1 = attachment_urls(&dav, s1);
    assert_eq!((added.assets.uploaded, added.assets.reused), (1, 5));
    assert!(urls1.iter().any(|u| u.ends_with("/attachments/p_new/extra.pdf")));
    assert!(!urls1.iter().any(|u| u.contains("/p1") || u.contains("/p2") || u.contains("/snapshots") || u.contains("/notes")));
    (local, base) = (added.applied.local_workspace, added.applied.cloud_workspace);
    assert_modified_attachment_and_manual_audit(&mut dav, root.path(), local, base);
}

/// 验证本地修改附件仅探测改动物并分配新版本，手动同步仍全量审计。
fn assert_modified_attachment_and_manual_audit(
    dav: &mut DirtyAuditDav, root: &Path, local: WorkspaceSnapshot, base: WorkspaceSnapshot,
) {
    let old_name = local.papers[0].attachments[1].cloud_name.clone();
    fs::write(&local.papers[0].attachments[1].path, b"modified sub pdf payload longer").unwrap();
    let s_mod = dav.requests.len();
    let modified = run_sync(dav, root, local, Some(base), true, 300);
    let urls_mod = attachment_urls(dav, s_mod);
    let new_name = &modified.applied.cloud_workspace.papers[0].attachments[1].cloud_name;
    assert_ne!(new_name, &old_name);
    assert_eq!((modified.assets.uploaded, modified.assets.reused), (1, 5));
    assert!(urls_mod.iter().any(|u| u.ends_with(&format!("/attachments/{new_name}"))));
    assert!(!urls_mod.iter().any(|u| u.contains("/p2") || u.contains("/snapshots") || u.contains("/notes") || u.contains("/p_new")));
    let s_manual = dav.requests.len();
    let manual = run_sync(dav, root, modified.applied.local_workspace, Some(modified.applied.cloud_workspace), false, 400);
    let urls_manual = attachment_urls(dav, s_manual);
    assert_eq!(manual.assets.reused, 6);
    for seg in ["/attachments/p1.pdf", "/attachments/p2/att3.pdf", "/attachments/snapshots/p1/s1.png",
        "/attachments/notes/n1/img.png", "/attachments/p_new/extra.pdf"] {
        assert!(urls_manual.iter().any(|u| u.ends_with(seg)), "missing full audit probe for {seg}");
    }
}

/// 验证台账缺少强 ETag 或旧台账缺少本地签名时均 fail-closed 局部核验。
#[test]
fn missing_strong_etag_or_local_sig_fails_closed_for_that_item() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = DirtyAuditDav::new();
    let first = run_sync(&mut dav, root.path(), multi_dir_workspace(root.path()), None, false, 100);
    let opts = DirtyAuditDav::opts();
    let mut ledger = load_asset_ledger(root.path());
    let objs = &mut ledger.folders.get_mut(&opts.folder_url).unwrap().objects;
    objs.get_mut("p2/att3.pdf").unwrap().etag = None;
    objs.get_mut("snapshots/p1/s1.png").unwrap().local_sig = None;
    save_asset_ledger(root.path(), &ledger).unwrap();
    let s1 = dav.requests.len();
    let checked = run_sync(&mut dav, root.path(), first.applied.local_workspace, Some(first.applied.cloud_workspace), true, 200);
    let urls1 = attachment_urls(&dav, s1);
    assert!(urls1.iter().any(|u| u.ends_with("/attachments/p2/att3.pdf")));
    assert!(urls1.iter().any(|u| u.ends_with("/attachments/snapshots/p1/s1.png")));
    assert!(!urls1.iter().any(|u| u.contains("/p1.pdf") || u.contains("/p1/att2.pdf") || u.contains("/notes")));
    assert!(dav.requests[s1..].iter().any(|r| r.method == WebDavMethod::Get && r.url.ends_with("/attachments/p2/att3.pdf")));
    let ledger2 = load_asset_ledger(root.path());
    let objs2 = &ledger2.folders[&opts.folder_url].objects;
    assert!(objs2["p2/att3.pdf"].etag.is_some() && objs2["snapshots/p1/s1.png"].local_sig.is_some());
    let s2 = dav.requests.len();
    let clean = run_sync(&mut dav, root.path(), checked.applied.local_workspace, Some(checked.applied.cloud_workspace), true, 300);
    assert!(attachment_urls(&dav, s2).is_empty() && clean.assets.reused == 5);
}

/// 构造单条模拟 HTTP 响应。
fn make_resp(status: u16, body: Vec<u8>, etag: Option<&str>) -> WebDavResponse {
    let mut headers = BTreeMap::new();
    if let Some(e) = etag { headers.insert("etag".into(), e.to_owned()); }
    WebDavResponse { status, headers, body }
}

/// 构造含强 ETag 与长度的 PROPFIND XML 节点。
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
