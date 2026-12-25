//! 云端附件内容身份的独立回归测试。
mod common;
use common::{MockWebDav, ws_with_papers};
use litboard_protocol::WorkspaceSnapshot;
use litboard_sync::{FullSyncCommitParams, FullSyncCommitResult, SyncMode, SyncPlanInput, WebDavMethod,
    WebDavOptions, WebDavRequest, WebDavResponse, WebDavTransport, SyncError,
    apply_sync_plan, commit_full_sync_to_webdav, create_sync_plan, read_remote_library};
use std::{collections::BTreeMap, fs, path::Path};

impl WebDavTransport for &mut MockWebDav {
    /// 向内存模拟器转发同步请求。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        (**self).execute(req)
    }
}

/// 构造指定远端目录的测试配置。
fn options(folder: &str) -> WebDavOptions {
    let folder_url = format!("https://dav.example.test/dav/{folder}");
    WebDavOptions { file_url: format!("{folder_url}/litboard-library.json"),
        attachments_url: format!("{folder_url}/attachments"), folder_url,
        ..MockWebDav::default_options() }
}

/// 构造包含本地合成文件的题录。
fn local(root: &Path) -> WorkspaceSnapshot {
    let pdf = root.join("sample.pdf");
    fs::write(&pdf, b"correct PDF").unwrap();
    serde_json::from_value(serde_json::json!({"papers":[{"id":"p1", "title":"Local sample",
        "updatedAt":1, "attachments":[{"id":"a1", "kind":"pdf", "fileName":"sample.pdf", "path":pdf}]}]})).unwrap()
}

/// 按远端当前状态生成计划并提交。
fn commit<T: WebDavTransport>(mut dav: T, root: &Path, folder: &str, opts: &WebDavOptions,
    local: WorkspaceSnapshot) -> Result<FullSyncCommitResult, SyncError> {
    let remote = read_remote_library(&mut dav, opts)?;
    let plan = create_sync_plan(&SyncPlanInput { base: None, local, remote: remote.envelope.to_workspace(),
        mode: SyncMode::Sync, now: 10, remote_etag: remote.etag.clone(), pins: BTreeMap::new() });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), true)?;
    let params = FullSyncCommitParams { opts, base_url: "https://dav.example.test/dav", relative_folder: folder,
        config_dir: root, password: "", portable_local: None, sleep_enabled: false, now_ms: 10, skip_unchanged_assets: false };
    commit_full_sync_to_webdav(dav, &params, applied, remote.etag.as_deref())
}

/// 换端时同名同长异内容必须独立保存。
#[test]
fn same_length_collision_across_folders() {
    let temp = tempfile::tempdir().unwrap();
    let mut dav = MockWebDav::default();
    let first = commit(&mut dav, temp.path(), "A", &options("A"), local(temp.path())).unwrap();
    let old = &first.applied.local_workspace.papers[0].attachments[0].cloud_name;
    let collision = format!("/dav/B/attachments/{old}");
    dav.seed_file(&collision, b"foreign PDF".to_vec());
    dav.seed_file("/dav/B/litboard-library.json", serde_json::to_vec(&litboard_sync::create_sync_envelope(&ws_with_papers(vec![]))).unwrap());
    let second = commit(&mut dav, temp.path(), "B", &options("B"), first.applied.local_workspace).unwrap();
    let new = &second.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_eq!(dav.files[&collision].body, b"foreign PDF");
    assert_eq!(dav.files[&format!("/dav/B/attachments/{new}")].body, b"correct PDF");
    assert!(second.assets.failures.is_empty());
}

/// 统计实际附件请求并模拟不可靠版本。
#[derive(Default)]
struct CountedDav {
    server: MockWebDav,
    asset_gets: usize,
    asset_puts: usize,
    library_puts: usize,
    unreliable: Option<&'static str>,
    fail_get: bool,
    deny_listing: bool,
}

impl WebDavTransport for &mut CountedDav {
    /// 记录请求并模拟弱或缺失 ETag。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let asset = req.url.contains("/attachments/");
        if self.deny_listing && req.method == WebDavMethod::Propfind && req.url.contains("/attachments") {
            return Ok(WebDavResponse { status: 405, headers: BTreeMap::new(), body: Vec::new() });
        }
        if asset && req.method == WebDavMethod::Get {
            self.asset_gets += 1;
            if self.fail_get { return Err(SyncError::Transport("injected unreadable attachment".into())); }
        }
        if asset && req.method == WebDavMethod::Put { self.asset_puts += 1; }
        if req.method == WebDavMethod::Put && req.url.ends_with("litboard-library.json") { self.library_puts += 1; }
        let asset_put = asset && req.method == WebDavMethod::Put;
        let mut resp = self.server.execute(req)?;
        if asset_put && resp.is_success() && let Some(version) = self.unreliable {
            for (path, file) in &mut self.server.files {
                if path.contains("/attachments/") { file.etag = version.into(); }
            }
            resp.headers.insert("etag".into(), version.into());
        }
        Ok(resp)
    }
}

/// 同源稳定版本免下载，变更版本核对后另存。
#[test]
fn changed_etag_rechecks_content_and_preserves_original() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountedDav::default();
    let opts = options("A");
    let first = commit(&mut dav, root.path(), "A", &opts, local(root.path())).unwrap();
    let unchanged = commit(&mut dav, root.path(), "A", &opts, first.applied.local_workspace).unwrap();
    assert_eq!((dav.asset_gets, dav.asset_puts, dav.library_puts), (0, 1, 1));
    let name = &unchanged.applied.local_workspace.papers[0].attachments[0].cloud_name;
    let path = format!("/dav/A/attachments/{name}");
    dav.server.seed_file(&path, b"foreign PDF".to_vec());
    let changed = commit(&mut dav, root.path(), "A", &opts, unchanged.applied.local_workspace).unwrap();
    let correct = &changed.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_eq!(dav.server.files[&path].body, b"foreign PDF");
    assert_eq!(dav.server.files[&format!("/dav/A/attachments/{correct}")].body, b"correct PDF");
    assert_eq!((dav.asset_gets, dav.asset_puts, dav.library_puts), (1, 2, 2));
}

/// 账号变化时同地址同版本号仍需核对字节。
#[test]
fn same_etag_and_url_across_accounts() {
    let root = tempfile::tempdir().unwrap();
    let mut a = CountedDav::default();
    let mut opts = options("A");
    opts.headers.insert("Authorization".into(), "Basic YTpwdw==".into());
    let first = commit(&mut a, root.path(), "A", &opts, local(root.path())).unwrap();
    let path = format!("/dav/A/attachments/{}", first.applied.local_workspace.papers[0].attachments[0].cloud_name);
    let mut b = CountedDav::default();
    b.server.seed_file(&path, b"foreign PDF".to_vec());
    assert_eq!(a.server.files[&path].etag, b.server.files[&path].etag);
    opts.headers.insert("Authorization".into(), "Basic Yjpwdw==".into());
    let second = commit(&mut b, root.path(), "A", &opts, first.applied.local_workspace).unwrap();
    let correct = &second.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_eq!(b.server.files[&path].body, b"foreign PDF");
    assert_eq!(b.server.files[&format!("/dav/A/attachments/{correct}")].body, b"correct PDF");
    assert_eq!(b.asset_gets, 1);
}

/// 服务器无可信版本时每轮完整核对内容。
#[test]
fn missing_weak_and_malformed_etags_recheck_each_round() {
    for version in ["", "\"\"", "W/\"weak\"", "w/\"weak\"", "W/weak", "\"unmatched", "has space"] {
        let root = tempfile::tempdir().unwrap();
        let mut dav = CountedDav { unreliable: Some(version), ..Default::default() };
        let opts = options("A");
        let first = commit(&mut dav, root.path(), "A", &opts, local(root.path())).unwrap();
        assert_eq!((dav.asset_gets, dav.asset_puts, dav.library_puts), (1, 1, 1));
        let repeated = commit(&mut dav, root.path(), "A", &opts, first.applied.local_workspace).unwrap();
        assert_eq!((dav.asset_gets, dav.asset_puts, dav.library_puts), (2, 1, 1));
        let path = format!("/dav/A/attachments/{}", repeated.applied.local_workspace.papers[0].attachments[0].cloud_name);
        dav.server.files.get_mut(&path).unwrap().body = b"foreign PDF".to_vec();
        let changed = commit(&mut dav, root.path(), "A", &opts, repeated.applied.local_workspace).unwrap();
        let correct = &changed.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
        assert_eq!(dav.server.files[&path].body, b"foreign PDF");
        assert_eq!(dav.server.files[&format!("/dav/A/attachments/{correct}")].body, b"correct PDF");
    }
}

/// 缺少本机原件时拒绝错挂并保留远端库。
#[test]
fn missing_source_cannot_adopt_foreign_bytes() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountedDav::default();
    let first = commit(&mut dav, root.path(), "A", &options("A"), local(root.path())).unwrap();
    let mut local = first.applied.local_workspace;
    let att = &mut local.papers[0].attachments[0];
    fs::remove_file(&att.path).unwrap();
    let path = format!("/dav/B/attachments/{}", att.cloud_name);
    dav.server.seed_file(&path, b"foreign PDF".to_vec());
    assert!(commit(&mut dav, root.path(), "B", &options("B"), local.clone()).is_err());
    assert!(!dav.server.files.contains_key("/dav/B/litboard-library.json"));
    assert_eq!(dav.server.files[&path].body, b"foreign PDF");
    let mut no_digest = local.clone();
    no_digest.papers[0].attachments[0].cloud_hash = None;
    assert!(commit(&mut dav, root.path(), "B", &options("B"), no_digest).is_err());
    assert!(!dav.server.files.contains_key("/dav/B/litboard-library.json"));
    dav.server.seed_file(&path, b"correct PDF".to_vec());
    let restored = commit(&mut dav, root.path(), "B", &options("B"), local).unwrap();
    assert_eq!(restored.assets.downloaded, 1);
    assert_eq!(fs::read(&restored.applied.local_workspace.papers[0].attachments[0].path).unwrap(), b"correct PDF");
}

/// 无法读取冲突对象时拒绝报告同步成功。
#[test]
fn unreadable_remote_content_cannot_commit() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountedDav::default();
    let first = commit(&mut dav, root.path(), "A", &options("A"), local(root.path())).unwrap();
    let name = &first.applied.local_workspace.papers[0].attachments[0].cloud_name;
    dav.server.seed_file(&format!("/dav/B/attachments/{name}"), b"foreign PDF".to_vec());
    dav.fail_get = true;
    assert!(commit(&mut dav, root.path(), "B", &options("B"), first.applied.local_workspace).is_err());
    assert_eq!(dav.library_puts, 1);
    assert_eq!(dav.asset_puts, 1);
}

/// 创建笔记文件、截图和快照目录。
fn all_assets(root: &Path) -> WorkspaceSnapshot {
    let mut ws = local(root);
    let picture = root.join("capture.png");
    fs::write(&picture, b"capture bytes").unwrap();
    let snapshot = root.join("web");
    fs::create_dir(&snapshot).unwrap();
    fs::write(snapshot.join("index.html"), b"snapshot bytes").unwrap();
    ws.papers[0].attachments.push(serde_json::from_value(serde_json::json!({
        "id":"s1", "kind":"snapshot", "fileName":"index.html", "path":snapshot
    })).unwrap());
    ws.papers[0].pdf_annotations.push(serde_json::from_value(serde_json::json!({
        "id":"ann1", "type":"snapshot", "attachmentId":"a1", "imagePath":picture,
        "color":"#ffff00", "position":{"pageIndex":0}, "createdAt":1, "updatedAt":1
    })).unwrap());
    ws.notes.push(serde_json::from_value(serde_json::json!({"id":"n1", "content":"note", "createdAt":1, "updatedAt":1,
        "assets":[{"fileName":"capture.png", "path":picture, "addedAt":1}]})).unwrap());
    ws
}

/// 按资产类型取得题录引用。
fn asset_names(ws: &WorkspaceSnapshot) -> [&str; 4] {
    let paper = &ws.papers[0];
    let pdf = paper.attachments.iter().find(|a| a.kind == "pdf").unwrap();
    let snapshot = paper.attachments.iter().find(|a| a.kind == "snapshot").unwrap();
    [&pdf.cloud_name, &snapshot.cloud_name, paper.pdf_annotations[0].cloud_name.as_deref().unwrap(),
        &ws.notes[0].assets.as_ref().unwrap()[0].cloud_name]
}

/// 核对各类附件在新目标均独立附上。
#[test]
fn all_asset_types_preserve_colliding_objects() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = MockWebDav::default();
    let first = commit(&mut dav, root.path(), "A", &options("A"), all_assets(root.path())).unwrap();
    assert_eq!(first.assets.uploaded, 4);
    let originals: BTreeMap<_, _> = dav.files.iter().filter_map(|(path, obj)|
        path.strip_prefix("/dav/A/attachments/").map(|name| (name.to_owned(), obj.body.clone()))).collect();
    let mut foreign = BTreeMap::new();
    for (name, bytes) in &originals {
        let mut changed = bytes.clone();
        changed[0] ^= 1;
        let path = format!("/dav/B/attachments/{name}");
        dav.seed_file(&path, changed.clone());
        foreign.insert(path, changed);
    }
    let original_names = asset_names(&first.applied.local_workspace).map(str::to_owned);
    let second = commit(&mut dav, root.path(), "B", &options("B"), first.applied.local_workspace).unwrap();
    assert_eq!(second.assets.uploaded, 4);
    let fresh = asset_names(&second.applied.cloud_workspace);
    for (old, new) in original_names.iter().zip(fresh) {
        assert_ne!(old, new);
        assert_eq!(dav.files[&format!("/dav/B/attachments/{new}")].body, originals[old]);
    }
    assert!(foreign.iter().all(|(p, b)| &dav.files[p].body == b));
}

/// 旧台账只有摘要时不能优化掉实际核验。
#[test]
fn old_ledger_without_version_cannot_prove_remote_content() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountedDav::default();
    let opts = options("A");
    let first = commit(&mut dav, root.path(), "A", &opts, local(root.path())).unwrap();
    let att = &first.applied.local_workspace.papers[0].attachments[0];
    let mut ledger = litboard_sync::load_asset_ledger(root.path());
    let entry = ledger.folders.get_mut(&opts.folder_url).unwrap().objects.get_mut(&att.cloud_name).unwrap();
    entry.etag = None;
    entry.object_url = None;
    litboard_sync::save_asset_ledger(root.path(), &ledger).unwrap();
    let path = format!("/dav/A/attachments/{}", att.cloud_name);
    dav.server.files.get_mut(&path).unwrap().body = b"foreign PDF".to_vec();
    let second = commit(&mut dav, root.path(), "A", &opts, first.applied.local_workspace).unwrap();
    let new = &second.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_eq!(dav.server.files[&path].body, b"foreign PDF");
    assert_eq!(dav.server.files[&format!("/dav/A/attachments/{new}")].body, b"correct PDF");
    assert_eq!(dav.asset_gets, 1);
}

/// 未列出的并发对象也通过条件写保护。
#[test]
fn omitted_collision_and_head_version_fallback() {
    let root = tempfile::tempdir().unwrap();
    let mut dav = CountedDav { deny_listing: true, ..Default::default() };
    let opts = options("A");
    let path = "/dav/A/attachments/p1.pdf";
    dav.server.seed_file(path, b"foreign PDF".to_vec());
    let first = commit(&mut dav, root.path(), "A", &opts, local(root.path())).unwrap();
    let new = &first.applied.cloud_workspace.papers[0].attachments[0].cloud_name;
    assert_eq!(dav.server.files[path].body, b"foreign PDF");
    assert_eq!(dav.server.files[&format!("/dav/A/attachments/{new}")].body, b"correct PDF");
    let before = (dav.asset_gets, dav.asset_puts, dav.library_puts);
    let _ = commit(&mut dav, root.path(), "A", &opts, first.applied.local_workspace).unwrap();
    assert_eq!((dav.asset_gets, dav.asset_puts, dav.library_puts), before);
}
