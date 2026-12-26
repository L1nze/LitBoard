//! 普通同步按活动附件范围核验，避免遍历无关子树。

mod common;
use common::MockWebDav;
use litboard_protocol::WorkspaceSnapshot;
use litboard_sync::{AssetLedgerStore, FolderAssetLedger, FullSyncCommitParams, FullSyncCommitResult,
    LedgerObject, PacingProfile, SyncError, SyncMode, SyncPlanInput, WebDavMethod, WebDavOptions,
    WebDavRequest, WebDavResponse, WebDavTransport, apply_sync_plan, commit_full_sync_to_webdav,
    create_sync_envelope, create_sync_plan, read_remote_library, save_asset_ledger, sha256_hex};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Default)]
struct ScopeDav {
    server: MockWebDav,
    requests: Vec<WebDavRequest>,
    paginate: bool,
    omitted: Option<String>,
    listing_status: Option<u16>,
    get_status: Option<u16>,
}

impl WebDavTransport for &mut ScopeDav {
    /// 记录实际同步请求的方式与路径。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.requests.push(req.clone());
        if req.url.contains("/attachments") {
            let status = match req.method {
                WebDavMethod::Propfind => self.listing_status,
                WebDavMethod::Get => self.get_status,
                _ => None,
            };
            if let Some(status) = status {
                return Ok(WebDavResponse { status, headers: BTreeMap::new(), body: Vec::new() });
            }
        }
        let mut response = self.server.execute(req.clone())?;
        if req.method == WebDavMethod::Propfind && (self.paginate || self.omitted.is_some()) {
            response.body = listing_body(response.text()?, &req, self.paginate, self.omitted.as_deref());
        }
        Ok(response)
    }
}

/// 读取库并执行正常同步提交。
fn commit(mut dav: &mut ScopeDav, opts: &WebDavOptions, root: &Path, ws: WorkspaceSnapshot)
    -> Result<FullSyncCommitResult, SyncError> {
    let remote = read_remote_library(&mut dav, opts)?;
    let plan = create_sync_plan(&SyncPlanInput { base: Some(remote.envelope.to_workspace()), local: ws,
        remote: remote.envelope.to_workspace(), mode: SyncMode::Sync, now: 40,
        remote_etag: remote.etag.clone(), pins: BTreeMap::new() });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false)?;
    let p = FullSyncCommitParams { opts, base_url: "https://dav.example.test/dav", relative_folder: "LitBoard",
        config_dir: root, password: "", portable_local: None, sleep_enabled: false, now_ms: 40, skip_unchanged_assets: false };
    commit_full_sync_to_webdav(dav, &p, applied, remote.etag.as_deref())
}

/// 填充与当前库无关的历史附件目录。
fn seed_history(dav: &mut ScopeDav, count: usize) {
    for i in 0..count {
        dav.server.seed_file(&format!("/dav/LitBoard/attachments/old{i}/asset.txt"), vec![0; 12]);
    }
}

/// 零活动附件同步请求数与历史目录数量无关。
#[test]
fn empty_asset_scope_skips_history_tree() {
    let mut counts = Vec::new();
    for count in [0, 100, 1000] {
        let root = tempfile::tempdir().unwrap();
        let opts = MockWebDav::default_options();
        let mut dav = ScopeDav::default();
        let ws: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({"papers":[{"id":"p","title":"Paper","updatedAt":10}]})).unwrap();
        dav.server.seed_file(&opts.file_url, serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
        seed_history(&mut dav, count);
        commit(&mut dav, &opts, root.path(), ws).unwrap();
        counts.push(dav.requests.len());
    }
    println!("no active assets, requests={counts:?}");
    assert!(counts.iter().all(|&count| count <= 4));
    assert!(counts.windows(2).all(|pair| pair[0] == pair[1]));
}

/// 仅为请求的分页范围及可见文件组装 XML。
fn listing_body(xml: &str, req: &WebDavRequest, paginate: bool, omitted: Option<&str>) -> Vec<u8> {
    let (start, len) = if paginate && let Some(range) = req.headers.get("Range") {
        let (start, end) = range.strip_prefix("rows=").unwrap().split_once('-').unwrap();
        let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
        (start, end - start + 1)
    } else { (0, usize::MAX) };
    let mut out = String::from("<d:multistatus xmlns:d=\"DAV:\">");
    let entries = xml.split("<d:response>").skip(1)
        .filter_map(|entry| entry.split_once("</d:response>").map(|(block, _)| block))
        .filter(|entry| omitted.is_none_or(|name| !entry.contains(&format!("/{name}</d:href>"))));
    for entry in entries.skip(start).take(len) {
        out.push_str("<d:response>");
        out.push_str(entry);
        out.push_str("</d:response>");
    }
    out.push_str("</d:multistatus>");
    out.into_bytes()
}

/// 构造真实同源版本凭证及相同内容的本机源件。
fn seed_active(dav: &mut ScopeDav, opts: &WebDavOptions, root: &Path, count: usize) -> WorkspaceSnapshot {
    let path = root.join("source.pdf");
    let body = b"isolated synthetic content";
    fs::write(&path, body).unwrap();
    let hash = sha256_hex(body);
    let mut objects = BTreeMap::new();
    let attachments: Vec<_> = (0..count).map(|i| {
        let name = format!("active/{i:04}.pdf");
        let url = format!("{}/{name}", opts.attachments_url);
        let etag = dav.server.seed_file(&url, body.to_vec());
        objects.insert(name.clone(), LedgerObject { hash: hash.clone(), size: body.len() as u64,
            etag: Some(etag), object_url: Some(url), updated_at: 1, local_sig: None });
        serde_json::json!({"id":format!("a{i}"), "kind":"pdf", "path":path,
            "cloudName":name, "cloudHash":hash, "cloudSize":body.len(), "fileName":format!("{i}.pdf")})
    }).collect();
    let folder = FolderAssetLedger { objects, ..Default::default() };
    let ledger = AssetLedgerStore { version: 2, remote_key: Some(litboard_sync::ledger_store::remote_key(opts)),
        folders: BTreeMap::from([(opts.folder_url.clone(), folder)]) };
    save_asset_ledger(root, &ledger).unwrap();
    let mut ws: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({"papers":[{"id":"p","title":"Paper","updatedAt":10,"attachments":attachments}]})).unwrap();
    litboard_sync::envelope::reproject_primary_pdf(&mut ws.papers[0]);
    dav.server.seed_file(&opts.file_url, serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
    ws
}

/// 已删除实体及旧台账不触发附件查询。
#[test]
fn inactive_objects_and_stale_ledger_skip_history_tree() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = ScopeDav::default();
    let mut ws = seed_active(&mut dav, &opts, root.path(), 2);
    ws.papers[0].deleted_at = Some(11);
    ws.papers[0].updated_at = 11;
    dav.server.seed_file(&opts.file_url, serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
    seed_history(&mut dav, 1000);
    dav.server.head_override_status = Some(405);
    dav.listing_status = Some(405);
    let before = dav.server.files["/dav/LitBoard/litboard-library.json"].body.clone();
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    assert_eq!(dav.requests.len(), 3);
    assert!(dav.requests.iter().all(|req| req.method == WebDavMethod::Get));
    assert_eq!(result.assets.verified, 0);
    assert_eq!(dav.server.files["/dav/LitBoard/litboard-library.json"].body, before);
}

/// 大批有效文件合并成两次直接父目录分页查询。
#[test]
fn active_batch_uses_parent_pages_and_real_versions() {
    let root = tempfile::tempdir().unwrap();
    let opts = WebDavOptions { pacing: PacingProfile::Free, ..MockWebDav::default_options() };
    let mut dav = ScopeDav { paginate: true, ..Default::default() };
    let ws = seed_active(&mut dav, &opts, root.path(), 751);
    seed_history(&mut dav, 1000);
    let last = "/dav/LitBoard/attachments/active/0750.pdf";
    dav.server.seed_file(last, b"isolated synthetic content".to_vec());
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    assert_eq!(result.assets.verified, 751);
    let asset_requests: Vec<_> = dav.requests.iter().filter(|r| r.url.contains("/attachments")).collect();
    assert_eq!(asset_requests.len(), 3);
    assert_eq!(asset_requests[0].headers.get("Range").map(String::as_str), Some("rows=0-749"));
    assert_eq!(asset_requests[1].headers.get("Range").map(String::as_str), Some("rows=750-1499"));
    assert!(asset_requests[..2].iter().all(|r| r.method == WebDavMethod::Propfind
        && r.url.ends_with("/attachments/active")));
    assert!(asset_requests.iter().all(|r| r.headers.get("Cache-Control").map(String::as_str) == Some("no-cache")));
    assert_eq!(asset_requests[2].method, WebDavMethod::Get);
    assert!(asset_requests[2].url.ends_with(last));
}

/// 不支持 HEAD 时只回退该对象的直接父目录。
#[test]
fn single_asset_head_falls_back_to_its_parent() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = ScopeDav::default();
    let ws = seed_active(&mut dav, &opts, root.path(), 1);
    seed_history(&mut dav, 1000);
    dav.server.head_override_status = Some(405);
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    assert_eq!(result.assets.verified, 1);
    assert_eq!(dav.requests.len(), 5);
    let listings: Vec<_> = dav.requests.iter().filter(|r| r.method == WebDavMethod::Propfind).collect();
    assert_eq!(listings.len(), 1);
    assert!(listings[0].url.ends_with("/attachments/active"));
    assert!(dav.requests.iter().all(|r| r.method != WebDavMethod::Put));
}

/// 局部清单漏项不得跳过对已存在冲突对象的实读。
#[test]
fn omitted_object_is_read_and_collision_preserved() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = ScopeDav::default();
    let ws = seed_active(&mut dav, &opts, root.path(), 2);
    let name = "active/0001.pdf";
    let path = format!("/dav/LitBoard/attachments/{name}");
    dav.server.seed_file(&path, b"foreign content".to_vec());
    dav.omitted = Some(name.into());
    dav.server.head_override_status = Some(405);
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    let new_name = &result.applied.cloud_workspace.papers[0].attachments[1].cloud_name;
    assert_ne!(new_name, name);
    assert_eq!(dav.server.files[&path].body, b"foreign content");
    assert_eq!(dav.server.files[&format!("/dav/LitBoard/attachments/{new_name}")].body, b"isolated synthetic content");
    assert!(dav.requests.iter().any(|r| r.method == WebDavMethod::Get && r.url.ends_with(&path)));
    assert!(!dav.requests.iter().any(|r| r.method == WebDavMethod::Put && r.url.ends_with(&path)));
    assert!(dav.requests.iter().filter(|r| r.method == WebDavMethod::Propfind && r.url.contains("/attachments"))
        .all(|r| r.url.ends_with("/attachments/active")));
}

/// 未登记的待补目标可按同一父目录复用已有附件。
#[test]
fn pending_batch_queries_only_its_target_parent() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = ScopeDav::default();
    let mut ws = seed_active(&mut dav, &opts, root.path(), 2);
    for asset in &mut ws.papers[0].attachments {
        asset.kind = "file".into();
        asset.cloud_name.clear();
        asset.cloud_hash = None;
        asset.cloud_size = None;
        dav.server.seed_file(&format!("/dav/LitBoard/attachments/p/{}.pdf", asset.id.as_str()),
            b"isolated synthetic content".to_vec());
    }
    litboard_sync::envelope::reproject_primary_pdf(&mut ws.papers[0]);
    dav.server.seed_file(&opts.file_url, serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
    seed_history(&mut dav, 1000);
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    assert_eq!((result.assets.verified, result.assets.uploaded), (2, 0));
    let assets: Vec<_> = dav.requests.iter().filter(|r| r.url.contains("/attachments")).collect();
    assert_eq!(assets.iter().map(|r| r.method).collect::<Vec<_>>(),
        [WebDavMethod::Propfind, WebDavMethod::Get, WebDavMethod::Get]);
    assert!(assets[0].url.ends_with("/attachments/p"));
}

/// 对象查无结果后仍只能条件创建。
#[test]
fn missing_registered_object_is_recreated_conditionally() {
    let root = tempfile::tempdir().unwrap();
    let opts = MockWebDav::default_options();
    let mut dav = ScopeDav::default();
    let ws = seed_active(&mut dav, &opts, root.path(), 2);
    let path = "/dav/LitBoard/attachments/active/0001.pdf";
    dav.server.files.remove(path);
    dav.server.head_override_status = Some(405);
    let result = commit(&mut dav, &opts, root.path(), ws).unwrap();
    assert_eq!((result.assets.verified, result.assets.uploaded), (1, 1));
    assert_eq!(dav.server.files[path].body, b"isolated synthetic content");
    let calls: Vec<_> = dav.requests.iter().filter(|r| r.url.ends_with(path)).collect();
    assert_eq!(calls[calls.len() - 2].method, WebDavMethod::Get);
    let put = calls.last().unwrap();
    assert_eq!(put.method, WebDavMethod::Put);
    assert_eq!(put.headers.get("If-None-Match").map(String::as_str), Some("*"));
}

/// 真实读权限错误及限流均须停止，不能转为上传。
#[test]
fn unavailable_versions_respect_permissions_and_rate_limits() {
    let opts = MockWebDav::default_options();
    for (status, denied_get) in [(405, Some(403)), (429, None)] {
        let root = tempfile::tempdir().unwrap();
        let mut dav = ScopeDav { listing_status: Some(status), get_status: denied_get, ..Default::default() };
        let ws = seed_active(&mut dav, &opts, root.path(), 1);
        dav.server.head_override_status = Some(403);
        let result = commit(&mut dav, &opts, root.path(), ws);
        if status == 429 { assert!(matches!(result, Err(SyncError::RateLimited(_)))); }
        else { assert!(matches!(result, Err(SyncError::Transport(m)) if m.contains("403"))); }
        assert!(!dav.requests.iter().any(|r| matches!(r.method, WebDavMethod::Put | WebDavMethod::Mkcol)));
        if status == 429 { assert_eq!(dav.requests.last().unwrap().method, WebDavMethod::Propfind); }
    }
}
