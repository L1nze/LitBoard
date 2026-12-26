//! 坚果云 WebDAV 全链路测试：MKCOL、备份、附件/快照、503 限流与加密便携配置。

mod common;

use common::ws_with_papers;
use litboard_protocol::{AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, PaperSnapshot};
use litboard_sync::{
    AssetSyncContext, FullSyncCommitParams, FullSyncCommitResult, PacingProfile,
    PortableAgentProvider, PortableConfigPayload, SyncError, SyncMode, SyncPlanInput, WebDavMethod,
    WebDavOptions, WebDavRequest, WebDavResponse, WebDavTransport, apply_sync_plan,
    assert_not_rate_limited, check_rate_limit, commit_full_sync_to_webdav, create_sync_plan,
    decrypt_portable_config, encrypt_portable_config, load_asset_ledger, merge_portable_configs,
    persist_rate_limit_pause, read_remote_library, sanitize_cloud_assets, sha256_hex,
    sync_workspace_assets, unpack_snapshot_zip_atomic,
};
use litboard_types::{AttachmentId, PaperId};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;

/// 严格模拟坚果云行为的内存 WebDAV 服务端（要求先 MKCOL、记录 no-cache 与 Range）。
#[derive(Default)]
struct StrictJianguoyunMock {
    dirs: BTreeSet<String>,
    files: BTreeMap<String, (Vec<u8>, String)>,
    seq: u64,
    no_cache_gets: usize,
    saw_range_header: bool,
    fail_put_suffix: Option<String>,
}

impl StrictJianguoyunMock {
    /// 初始化仅含 `/dav` 根目录的坚果云模拟服务。
    fn new() -> Self {
        let mut s = Self::default();
        s.dirs.insert("/dav".into());
        s
    }

    /// 构造嵌套测试子目录 `Research/LitBoard-Rust-Test` 配置。
    fn nested_opts() -> WebDavOptions {
        let folder_url = "http://127.0.0.1:9/dav/Research/LitBoard-Rust-Test".to_owned();
        WebDavOptions {
            file_url: format!("{folder_url}/litboard-library.json"),
            attachments_url: format!("{folder_url}/attachments"),
            folder_url, headers: BTreeMap::new(), pacing: PacingProfile::Free,
        }
    }

    /// 检查父目录是否已存在。
    fn parent_exists(&self, path: &str) -> bool {
        path.rsplit_once('/').is_some_and(|(p, _)| p.is_empty() || self.dirs.contains(p))
    }

    /// 处理 `PUT`：父目录不存在返回 409，校验 `If-Match` / `If-None-Match`。
    fn handle_put(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        if self.fail_put_suffix.as_deref().is_some_and(|s| path.ends_with(s)) { return resp(500, Vec::new(), None); }
        if !self.parent_exists(path) { return resp(409, b"Parent Missing".to_vec(), None); }
        if req.headers.get("If-None-Match").map(String::as_str) == Some("*") && self.files.contains_key(path) { return resp(412, Vec::new(), None); }
        if let Some(et) = req.headers.get("If-Match") && self.files.get(path).map(|(_, e)| e.as_str()) != Some(et.as_str()) { return resp(412, Vec::new(), None); }
        self.seq += 1;
        let etag = format!("\"jgy-{}\"", self.seq);
        self.files.insert(path.to_owned(), (req.body.clone(), etag.clone()));
        resp(201, Vec::new(), Some(&etag))
    }

    /// 处理 `PROPFIND`：目录无尾斜杠但带 `<d:collection/>`（严格模拟坚果云 XML）。
    fn handle_propfind(&mut self, dir: &str, req: &WebDavRequest) -> WebDavResponse {
        if req.headers.get("Range").is_some_and(|v| v.starts_with("rows=")) { self.saw_range_header = true; }
        if !self.dirs.contains(dir) { return resp(404, Vec::new(), None); }
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">"#);
        xml.push_str(&prop_xml(dir, true, ""));
        for d in &self.dirs {
            if let Some(r) = d.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') { xml.push_str(&prop_xml(d, true, "")); }
        }
        for (p, (_, e)) in &self.files {
            if let Some(r) = p.strip_prefix(&prefix) && !r.is_empty() && !r.contains('/') { xml.push_str(&prop_xml(p, false, e)); }
        }
        xml.push_str("</d:multistatus>");
        resp(207, xml.into_bytes(), None)
    }
}

impl WebDavTransport for StrictJianguoyunMock {
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let path = url_path(&req.url);
        let r = match req.method {
            WebDavMethod::Get => {
                if req.headers.get("Cache-Control").map(String::as_str) == Some("no-cache") { self.no_cache_gets += 1; }
                self.files.get(&path).map_or_else(|| resp(404, Vec::new(), None), |(b, e)| resp(200, b.clone(), Some(e)))
            }
            WebDavMethod::Mkcol => {
                if !self.parent_exists(&path) { resp(409, Vec::new(), None) }
                else if self.dirs.insert(path) { resp(201, Vec::new(), None) } else { resp(405, Vec::new(), None) }
            }
            WebDavMethod::Put => self.handle_put(&path, &req),
            WebDavMethod::Propfind => self.handle_propfind(&path, &req),
            WebDavMethod::Copy => {
                let dst = req.headers.get("Destination").map(|u| url_path(u)).unwrap_or_default();
                if let Some((b, _)) = self.files.get(&path).cloned() && self.parent_exists(&dst) {
                    self.seq += 1;
                    self.files.insert(dst, (b, format!("\"jgy-{}\"", self.seq)));
                    resp(201, Vec::new(), None)
                } else { resp(404, Vec::new(), None) }
            }
            WebDavMethod::Delete => resp(if self.files.remove(&path).is_some() { 204 } else { 404 }, Vec::new(), None),
            _ => resp(200, Vec::new(), None),
        };
        Ok(r)
    }
}

impl WebDavTransport for &mut StrictJianguoyunMock {
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> { (**self).execute(req) }
}

/// 构造含真实二进制 PDF、截图批注与目录快照的测试文献对。
fn build_device_a_papers(root: &Path) -> (Vec<PaperSnapshot>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let (pdf_path, png_path, snap_dir) = (root.join("paper1.pdf"), root.join("snap1.png"), root.join("web-snap"));
    fs::create_dir_all(snap_dir.join("assets")).expect("snap dir");
    let pdf_bytes: Vec<u8> = (0..45_000u32).map(|i| ((i * 31 + 7) & 0xff) as u8).collect();
    let (png_bytes, html_bytes) = (b"\x89PNG\r\n\x1a\nfake-png".to_vec(), b"<html><h1>Snap</h1></html>".to_vec());
    fs::write(&pdf_path, &pdf_bytes).unwrap();
    fs::write(&png_path, &png_bytes).unwrap();
    fs::write(snap_dir.join("index.html"), &html_bytes).unwrap();
    fs::write(snap_dir.join("assets/fig.bin"), b"\x00\xff\xfe\x80").unwrap();
    let mut p1: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p1", "title": "Paper One", "updatedAt": 100})).unwrap();
    p1.attachments.push(make_att("a1", "pdf", "paper1.pdf", &pdf_path));
    p1.pdf_annotations.push(AnnotationSnapshot {
        id: "ann1".into(), kind: "snapshot".into(), color: "#ff0".into(), attachment_id: "a1".into(),
        tags: vec![], text: String::new(), comment: String::new(),
        position: AnnotationPositionSnapshot { page_index: Some(0), rects: vec![], cfi: None, text_anchor: None, points: None },
        created_at: 100, updated_at: 100, source_library_id: None, zotero_key: None,
        image_path: Some(png_path.to_string_lossy().into_owned()), cloud_name: None, cloud_hash: None, cloud_size: None, source_status: None,
    });
    let mut p2: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p2", "title": "Paper Two", "updatedAt": 100})).unwrap();
    p2.attachments.push(make_att("s1", "snapshot", "index.html", &snap_dir));
    (vec![p1, p2], pdf_bytes, png_bytes, html_bytes)
}

/// 构造待上传的本地附件快照。
fn make_att(id: &str, kind: &str, name: &str, path: &Path) -> AttachmentSnapshot {
    AttachmentSnapshot {
        id: AttachmentId::new(id).unwrap(), kind: kind.into(), file_name: name.into(),
        path: path.to_string_lossy().into_owned(), fingerprint: String::new(), cloud_name: String::new(),
        sync_signature: String::new(), source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 100,
    }
}

/// 验证设备 A 二次修改同步触发覆盖前备份且附件签名命中零重传。
fn assert_second_sync_backup_and_fast_path(
    dav: &mut StrictJianguoyunMock, opts: &WebDavOptions, dir_a: &Path, first: FullSyncCommitResult,
) {
    let mut ws2 = first.applied.local_workspace.clone();
    ws2.papers[0].title = "Paper One Updated".into();
    ws2.papers[0].updated_at = 2000;
    let remote_mid = read_remote_library(&mut *dav, opts).expect("read mid");
    let plan = create_sync_plan(&SyncPlanInput {
        base: Some(first.applied.cloud_workspace), local: ws2, remote: remote_mid.envelope.to_workspace(),
        mode: SyncMode::Sync, now: 2000, remote_etag: remote_mid.etag.clone(), pins: BTreeMap::new(),
    });
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).expect("apply a2");
    let params = FullSyncCommitParams {
        opts, base_url: "http://127.0.0.1:9/dav", relative_folder: "Research/LitBoard-Rust-Test",
        config_dir: dir_a, password: "pass", portable_local: None, sleep_enabled: false, now_ms: 2000, skip_unchanged_assets: false,
    };
    let res = commit_full_sync_to_webdav(&mut *dav, &params, applied, remote_mid.etag.as_deref()).expect("commit a2");
    assert!(res.backup_created && res.assets.uploaded == 0 && res.assets.verified == 3);
    assert!(dav.saw_range_header);
    assert!(dir_a.join("sync-history").read_dir().unwrap().count() >= 1);
    assert!(dav.files.keys().any(|k| k.contains("/backups/library-")));
}

/// 验证设备 B 从云端恢复全部文献、PDF、截图与快照目录且 SHA-256 一致。
fn assert_device_b_restore(
    dav: &mut StrictJianguoyunMock, opts: &WebDavOptions, dir_b: &Path, pdf: &[u8], png: &[u8], html: &[u8],
) {
    let remote_b = read_remote_library(&mut *dav, opts).expect("read b");
    let plan_b = create_sync_plan(&SyncPlanInput {
        base: None, local: ws_with_papers(vec![]), remote: remote_b.envelope.to_workspace(),
        mode: SyncMode::Restore, now: 3000, remote_etag: remote_b.etag.clone(), pins: BTreeMap::new(),
    });
    let applied_b = apply_sync_plan(&plan_b, &BTreeMap::new(), false).expect("apply b");
    let params = FullSyncCommitParams {
        opts, base_url: "http://127.0.0.1:9/dav", relative_folder: "Research/LitBoard-Rust-Test",
        config_dir: dir_b, password: "pass", portable_local: None, sleep_enabled: false, now_ms: 3000, skip_unchanged_assets: false,
    };
    let res_b = commit_full_sync_to_webdav(&mut *dav, &params, applied_b, remote_b.etag.as_deref()).expect("commit b");
    assert_eq!(res_b.assets.downloaded, 3);
    let b_p1 = res_b.applied.local_workspace.papers.iter().find(|p| p.id == PaperId::new("p1").unwrap()).unwrap();
    let b_p2 = res_b.applied.local_workspace.papers.iter().find(|p| p.id == PaperId::new("p2").unwrap()).unwrap();
    assert_eq!(sha256_hex(&fs::read(&b_p1.attachments[0].path).unwrap()), sha256_hex(pdf));
    assert_eq!(sha256_hex(&fs::read(b_p1.pdf_annotations[0].image_path.as_deref().unwrap()).unwrap()), sha256_hex(png));
    assert_eq!(fs::read(Path::new(&b_p2.attachments[0].path).join("index.html")).unwrap(), html);
}

/// 验证逐段 MKCOL、覆盖前备份、二进制与快照同步、no-cache 核读及跨设备还原。
#[test]
fn jianguoyun_mkcol_backup_assets_snapshot_and_nocache_verify() {
    let (mut dav, opts) = (StrictJianguoyunMock::new(), StrictJianguoyunMock::nested_opts());
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (papers, pdf, png, html) = build_device_a_papers(dir_a.path());
    let plan_a = create_sync_plan(&SyncPlanInput {
        base: None, local: ws_with_papers(papers), remote: ws_with_papers(vec![]),
        mode: SyncMode::Sync, now: 1000, remote_etag: None, pins: BTreeMap::new(),
    });
    let applied_a = apply_sync_plan(&plan_a, &BTreeMap::new(), false).expect("apply a");
    let params_a = FullSyncCommitParams {
        opts: &opts, base_url: "http://127.0.0.1:9/dav", relative_folder: "Research/LitBoard-Rust-Test",
        config_dir: dir_a.path(), password: "pass", portable_local: None, sleep_enabled: false, now_ms: 1000, skip_unchanged_assets: false,
    };
    let res_a = commit_full_sync_to_webdav(&mut dav, &params_a, applied_a, None).expect("commit a");
    assert!(res_a.assets.uploaded == 3 && dav.no_cache_gets >= 1 && dav.dirs.contains("/dav/Research/LitBoard-Rust-Test"));
    assert_second_sync_backup_and_fast_path(&mut dav, &opts, dir_a.path(), res_a);
    assert_device_b_restore(&mut dav, &opts, dir_b.path(), &pdf, &png, &html);
}

/// 验证上传失败与 ZIP 路径穿越拦截。
#[test]
fn object_first_invariant_and_zip_traversal_guard() {
    let mut dav = StrictJianguoyunMock::new();
    dav.dirs.extend(["/dav/Research".into(), "/dav/Research/LitBoard-Rust-Test".into()]);
    dav.fail_put_suffix = Some("p1.pdf".into());
    let dir = tempfile::tempdir().unwrap();
    let (papers, _, _, _) = build_device_a_papers(dir.path());
    let (mut ws, opts) = (ws_with_papers(papers), StrictJianguoyunMock::nested_opts());
    let (mut ledger, mut created) = (load_asset_ledger(dir.path()), BTreeSet::new());
    let mut versions = BTreeMap::new();
    let mut ctx = AssetSyncContext { opts: &opts, config_dir: dir.path(), known_remote: &mut versions, known_sizes: None, remote_workspace: None, ledger: &mut ledger, created_dirs: &mut created, now_ms: 100, ledger_dirty: 0, pacer_state: None, on_progress: None, skip_verified: None };
    let rep = sync_workspace_assets(&mut dav, &mut ws, &mut ctx).expect("partial ok");
    assert!(rep.failures.len() == 1 && rep.uploaded == 2 && ws.papers[0].attachments[0].cloud_name.is_empty());
    assert!(sanitize_cloud_assets(&ws, &rep.verified_names, Some(&BTreeSet::new()), None).workspace.papers[0].attachments[0].cloud_name.is_empty());

    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        zw.start_file("../escape.txt", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(b"evil").unwrap();
        zw.finish().unwrap();
    }
    assert!(matches!(unpack_snapshot_zip_atomic(&buf.into_inner(), &dir.path().join("safe_snap")), Err(SyncError::InvalidPayload(_))));
    assert!(!dir.path().join("escape.txt").exists());
}

/// 验证坚果云 503 限流正文识别、普通维护 503 区分与台账暂停守卫。
#[test]
fn jianguoyun_503_discrimination_and_ledger_pause_guard() {
    let (dir, folder) = (tempfile::tempdir().unwrap(), "https://dav.example.test/dav/LitBoard");
    let maint = resp(503, b"Service Temporarily Unavailable - Maintenance".to_vec(), None);
    assert!(matches!(check_rate_limit(&maint, None, 10_000), Err(SyncError::Transport(m)) if m.contains("503")));
    assert!(assert_not_rate_limited(dir.path(), folder, 10_000).is_ok());
    let limited = resp(503, b"<html>Too Many Requests (BlockedTemporarily)</html>".to_vec(), None);
    let Err(SyncError::RateLimited(pause)) = check_rate_limit(&limited, None, 10_000) else { panic!("expected RateLimited") };
    assert_eq!(pause.resume_at, 10_000 + 1_800_000);
    persist_rate_limit_pause(dir.path(), folder, &pause);
    assert!(matches!(assert_not_rate_limited(dir.path(), folder, 20_000), Err(SyncError::RateLimited(_))));
    assert!(assert_not_rate_limited(dir.path(), folder, pause.resume_at + 1).is_ok());
}

/// 验证 Electron 1.1.0 真实 scrypt+AES-256-GCM 向量解密与非破坏密钥合并。
#[test]
fn portable_config_electron_scrypt_vector_and_non_destructive_key_merge() {
    let electron_enc = r#"{"version":1,"kdf":"scrypt","salt":"ABEiM0RVZneImaq7zN3u/w==","iv":"obLD1OX2BwgJCgsM","tag":"szt6+Pcj3JYT5JUgfJzW9Q==","data":"BzESQ/gYL9ZRxokrr3XtITN25099Ak2aK5DlsA+Lt6TqFZMiOFuaIZ3gMN2mhwAru4cE7n6FkTYoMhUzhI1HnM0kCF20M8X5prgwjWxa10tcTBFn0RpHVyqgx/YSdjrNBJe4ZdFD4HGxyuFYhyA6hgaEO+Lym29w047PtNc6DqFnc731Kk4GtfDHyH47por+aXTGuYf5CUf5vtX8SlDXO/FDaL+l1AOdkVdSVmUthPI8oC4OdW4gOr0HlOfyCFEaQ/8+/RmUfHwjeYrAeZkeIWhkegNeTRMOi67J48lppSnIp7iMhr5Ukgt1Y4CMjVguFwtXRb+r1QruXy5+elW5cdekfszVzECOIpG3IcX5c6Sz0FBHhFdGi6rfu0jBOOrm92Un3Aa1G6NDu0+51AgJobLoTKRYJy6RGl9Cu2WMkIEO9chwAd0PZnsMjGSx+MLquAGbuZM5e5CWLqQQoRmWAhOiqTVFMYFgCZ2AqBLLZEr6"}"#;
    let remote = decrypt_portable_config(electron_enc, "jgy-app-pass-123").expect("decrypt electron vector");
    assert!(remote.translator_provider == "deepseek" && remote.translator_api_key == "sk-remote-trans" && remote.easyscholar_api_key == "es-remote");
    assert!(decrypt_portable_config(electron_enc, "wrong-pass").is_err());
    let local = PortableConfigPayload {
        version: 2, updated_at: 4000, translator_provider: "volc".into(), scigreat_api_key: "sg-local-must-keep".into(),
        agent_providers: vec![PortableAgentProvider {
            id: "openai".into(), name: "OpenAI".into(), protocol: "openai_chat".into(),
            base_url: "https://api.openai.com/v1".into(), models: vec!["gpt-4.1-mini".into()],
            api_key: "sk-local-ai-must-keep".into(), extra: BTreeMap::new(),
        }],
        ..Default::default()
    };
    let merged = merge_portable_configs(&local, &remote);
    assert_eq!(merged.merged.translator_api_key, "sk-remote-trans");
    assert_eq!(merged.merged.scigreat_api_key, "sg-local-must-keep");
    assert_eq!(merged.merged.agent_providers[0].api_key, "sk-local-ai-must-keep");
    let reenc = encrypt_portable_config(&merged.merged, "jgy-app-pass-123", 2).expect("re-encrypt");
    assert_eq!(decrypt_portable_config(&reenc, "jgy-app-pass-123").expect("roundtrip"), merged.merged);
}

/// 构造单条模拟响应。
fn resp(status: u16, body: Vec<u8>, etag: Option<&str>) -> WebDavResponse {
    let mut headers = BTreeMap::new();
    if let Some(e) = etag { headers.insert("etag".into(), e.to_owned()); }
    WebDavResponse { status, headers, body }
}
/// 构造单条 PROPFIND XML 响应项。
fn prop_xml(href: &str, is_dir: bool, etag: &str) -> String {
    let rt = if is_dir { "<d:collection/>" } else { "" };
    format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{rt}</d:resourcetype><d:getetag>{etag}</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
}
/// 提取 URL 路径部分。
fn url_path(u: &str) -> String {
    u.strip_prefix("http://").or_else(|| u.strip_prefix("https://")).and_then(|r| r.find('/').map(|i| &r[i..])).unwrap_or(u).trim_end_matches('/').to_owned()
}
