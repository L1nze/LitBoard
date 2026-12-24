//! 云端整理补传、实时清单及附件身份回归。
mod common;

use common::{MockWebDav, ws_with_papers};
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{CleanupManifest, MirrorApplyOptions, PacingProfile, SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport, apply_mirror_plan, create_mirror_plan, create_sync_envelope, parse_propfind_entries, sha256_hex, walk_remote_assets};
use std::collections::BTreeMap;
use std::path::Path;

const LIB: &str = "/dav/LitBoard/litboard-library.json";
const BOOK: &str = "/dav/LitBoard/attachments/p1/book.pdf";

/// 构造本机真实文件与云端登记。
fn local_book(root: &Path) -> WorkspaceSnapshot {
    let path = root.join("book.pdf");
    std::fs::write(&path, b"correct PDF").unwrap();
    let paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id":"p1", "key":"key1", "title":"Local", "addedAt":10, "updatedAt":200,
        "attachments":[{"id":"a1", "kind":"pdf", "fileName":"book.pdf", "path":path, "cloudName":"p1/book.pdf"}]
    })).unwrap();
    ws_with_papers(vec![paper])
}

/// 核验缺件在两种整理模式均能补传。
#[test]
fn mirror_repairs_missing_registered_file() {
    for archive in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut dav = MockWebDav::default();
        let opts = MockWebDav::default_options();
        let ws = local_book(tmp.path());
        let old = create_sync_envelope(&ws_with_papers(vec![common::sample_paper("old", "Old cloud", 100)]));
        dav.seed_file(LIB, serde_json::to_vec(&old).unwrap());
        dav.seed_file("/dav/LitBoard/attachments/orphan.pdf", b"orphan".to_vec());
        let plan = create_mirror_plan(&mut dav, &opts, &ws, "repair").unwrap();
        assert_eq!(plan.missing_assets, ["p1/book.pdf"]);
        let mut ledger = Default::default();
        let result = apply_mirror_plan(&mut dav, &opts, &plan, &ws,
            MirrorApplyOptions { confirm_local_authoritative:true, archive_extras:archive, now_ms:1 },
            tmp.path(), &mut ledger).unwrap();
        assert!(result.complete);
        assert_eq!(result.pending_attachments, 0);
        assert_eq!(dav.files[BOOK].body, b"correct PDF");
        let recorded = &result.local_workspace.papers[0].attachments[0];
        assert_eq!(recorded.cloud_hash.as_deref(), Some(sha256_hex(b"correct PDF").as_str()));
        let manifest: CleanupManifest = serde_json::from_slice(&dav.files["/dav/LitBoard/backups/cleanup-repair/manifest.json"].body).unwrap();
        assert_eq!(manifest.library, old);
        assert_eq!(result.moved, usize::from(archive));
        verify_repeat(&mut dav, tmp.path(), &result.local_workspace, &mut ledger);
    }
}

/// 重复整理使用最新登记，不产生多余写入。
fn verify_repeat(dav: &mut MockWebDav, dir: &Path, ws: &WorkspaceSnapshot, ledger: &mut litboard_sync::ledger_store::AssetLedgerStore) {
    let opts = MockWebDav::default_options();
    let plan = create_mirror_plan(dav, &opts, ws, "again").unwrap();
    let writes = dav.etag_seq;
    let result = apply_mirror_plan(dav, &opts, &plan, ws,
        MirrorApplyOptions { confirm_local_authoritative:true, archive_extras:false, now_ms:2 }, dir, ledger).unwrap();
    assert!(result.complete);
    assert_eq!(dav.etag_seq, writes);
}

struct Pages { calls: usize, scenario: &'static str }

/// 生成一个清单条目。
fn item(index: usize) -> String {
    format!(r#"<d:response><d:href>/dav/LitBoard/attachments/f{index}.pdf</d:href><d:propstat><d:prop><d:resourcetype/><d:getetag>"e{index}"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#)
}

impl WebDavTransport for Pages {
    /// 模拟正常、重复及截断的分页。
    fn execute(&mut self, _: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.calls += 1;
        let range = if self.calls == 1 || self.scenario == "repeat" { 0..750 } else { 750..751 };
        if self.calls > 1 {
            match self.scenario {
                "missing" => return Ok(WebDavResponse { status: 404, headers: BTreeMap::new(), body: vec![] }),
                "busy" => return Ok(WebDavResponse { status: 429, headers: BTreeMap::new(), body: vec![] }),
                "lost" => return Err(SyncError::Transport("offline".into())),
                _ => {}
            }
        }
        let mut xml = String::from(r#"<d:multistatus xmlns:d="DAV:">"#);
        for index in range { xml.push_str(&item(index)); }
        if self.calls > 1 && self.scenario == "overlap" {
            xml.push_str(&item(749).replace("e749", "changed"));
        }
        if self.calls > 1 && self.scenario == "partial" {
            xml.push_str("<d:response><d:href>/dav/LitBoard/attachments/not-finished");
        } else { xml.push_str("</d:multistatus>"); }
        Ok(WebDavResponse { status: 207, headers: BTreeMap::new(), body: xml.into_bytes() })
    }
}

/// 仅完整且无冲突的 751 项清单可信。
#[test]
fn strict_paged_inventory_rejects_truncation_and_overlap() {
    let mut opts = MockWebDav::default_options();
    opts.pacing = PacingProfile::Free;
    for scenario in ["complete", "partial", "overlap", "repeat", "missing", "busy", "lost"] {
        let mut dav = Pages { calls: 0, scenario };
        let listing = walk_remote_assets(&mut dav, &opts, true, None);
        match scenario {
            "complete" => assert_eq!(listing.unwrap().unwrap().len(), 751),
            "busy" => assert!(matches!(listing, Err(SyncError::RateLimited(_)))),
            "lost" => assert!(matches!(listing, Err(SyncError::Transport(_)))),
            _ => assert!(listing.unwrap().is_none(), "可信清单不应接受 {scenario}"),
        }
    }
}

/// 失败 propstat 的版本不得参与内容核验。
#[test]
fn strict_listing_uses_only_successful_properties() {
    let xml = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/LitBoard/attachments/a&amp;b</d:href>
        <d:propstat><d:prop><d:resourcetype/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
        <d:propstat><d:prop><d:getetag>"fake"</d:getetag></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
        </d:response></d:multistatus>"#;
    let base = MockWebDav::default_options().attachments_url;
    let listing = parse_propfind_entries(xml, &base, true).unwrap();
    assert_eq!(listing.files.get("a&b").map(String::as_str), Some(""));
    let failure = xml.replace("200 OK", "404 Not Found");
    assert!(parse_propfind_entries(&failure, &base, true).is_none());
    let no_type = xml.replace("<d:resourcetype/>", "<d:getetag>\"version\"</d:getetag>");
    assert!(parse_propfind_entries(&no_type, &base, true).is_none());
    let direct = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/LitBoard/attachments/a</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response></d:multistatus>"#;
    assert!(parse_propfind_entries(direct, &base, true).is_none());
    assert!(parse_propfind_entries(&format!("{xml} trailing"), &base, true).is_none());
}

/// 源件缺失且摘要冲突时保留旧库与旧物。
#[test]
fn mirror_bad_hash_and_missing_source_preserve_previous_library() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = local_book(tmp.path());
    let att = &mut ws.papers[0].attachments[0];
    att.cloud_hash = Some(sha256_hex(b"correct PDF"));
    att.cloud_size = Some(Some(11));
    std::fs::remove_file(&att.path).unwrap();
    let mut dav = MockWebDav::default();
    let opts = MockWebDav::default_options();
    let old = serde_json::to_vec(&create_sync_envelope(&ws_with_papers(vec![]))).unwrap();
    dav.seed_file(LIB, old.clone());
    dav.seed_file(BOOK, b"foreign PDF".to_vec());
    dav.seed_file("/dav/LitBoard/attachments/orphan.pdf", b"old".to_vec());
    let plan = create_mirror_plan(&mut dav, &opts, &ws, "bad").unwrap();
    let writes = dav.etag_seq;
    let result = apply_mirror_plan(&mut dav, &opts, &plan, &ws,
        MirrorApplyOptions { confirm_local_authoritative:true, archive_extras:true, now_ms:1 }, tmp.path(), &mut Default::default());
    assert!(matches!(result, Err(SyncError::GuardBlocked(_))));
    assert_eq!(dav.files[LIB].body, old);
    assert_eq!(dav.files[BOOK].body, b"foreign PDF");
    assert_eq!(dav.etag_seq, writes);
    assert_eq!(dav.move_count, 0);
}

struct Interrupted { dav: MockWebDav, fail_status: Option<u16> }
impl WebDavTransport for Interrupted {
    /// 在对象上传后模拟写库限流或传输中断。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if req.method == WebDavMethod::Put && req.url.ends_with(LIB) && let Some(status) = self.fail_status.take() {
            if status == 0 { return Err(SyncError::Transport("simulated allocation failure".into())); }
            return Ok(WebDavResponse { status, headers: BTreeMap::new(), body: vec![] });
        }
        self.dav.execute(req)
    }
}

/// 上传后中断保留旧库，重预览复用已上传对象。
#[test]
fn mirror_interrupted_commit_reuses_uploaded_assets() {
    for status in [0, 429, 412] {
        let tmp = tempfile::tempdir().unwrap();
        let ws = local_book(tmp.path());
        let opts = MockWebDav::default_options();
        let mut transport = Interrupted { dav: MockWebDav::default(), fail_status: Some(status) };
        let old = serde_json::to_vec(&create_sync_envelope(&ws_with_papers(vec![]))).unwrap();
        transport.dav.seed_file(LIB, old.clone());
        let plan = create_mirror_plan(&mut transport, &opts, &ws, "interrupted").unwrap();
        let mut ledger = Default::default();
        let apply = MirrorApplyOptions { confirm_local_authoritative:true, archive_extras:true, now_ms:1 };
        let res = apply_mirror_plan(&mut transport, &opts, &plan, &ws, apply, tmp.path(), &mut ledger);
        match status {
            429 => assert!(matches!(res, Err(SyncError::RateLimited(_)))),
            412 => assert!(matches!(res, Err(SyncError::RemoteChanged(_)))),
            _ => assert!(matches!(res, Err(SyncError::Transport(_)))),
        }
        assert_eq!(transport.dav.files[LIB].body, old);
        assert_eq!(transport.dav.move_count, 0);
        let etag = transport.dav.files[BOOK].etag.clone();
        let fresh = create_mirror_plan(&mut transport, &opts, &ws, "retry").unwrap();
        let done = apply_mirror_plan(&mut transport, &opts, &fresh, &ws, apply, tmp.path(), &mut ledger).unwrap();
        assert!(done.complete);
        assert_eq!(transport.dav.files[BOOK].etag, etag);
    }
}

/// 预览后多余对象变版时停止补传及归档。
#[test]
fn mirror_stale_extra_version_blocks_before_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = local_book(tmp.path());
    let opts = MockWebDav::default_options();
    let mut dav = MockWebDav::default();
    let old = serde_json::to_vec(&create_sync_envelope(&ws_with_papers(vec![]))).unwrap();
    dav.seed_file(LIB, old.clone());
    let extra = "/dav/LitBoard/attachments/extra.pdf";
    dav.seed_file(extra, b"old".to_vec());
    let plan = create_mirror_plan(&mut dav, &opts, &ws, "stale").unwrap();
    dav.seed_file(extra, b"new".to_vec());
    let writes = dav.etag_seq;
    let res = apply_mirror_plan(&mut dav, &opts, &plan, &ws,
        MirrorApplyOptions { confirm_local_authoritative:true, archive_extras:true, now_ms:1 }, tmp.path(), &mut Default::default());
    assert!(matches!(res, Err(SyncError::RemoteChanged(_))));
    assert_eq!(dav.etag_seq, writes);
    assert_eq!(dav.files[LIB].body, old);
    assert_eq!(dav.files[extra].body, b"new");
    assert!(!dav.files.contains_key(BOOK));
}

struct GoneFolder(MockWebDav);
impl WebDavTransport for GoneFolder {
    /// 根目录列出子目录，但随后子目录消失。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if req.method == WebDavMethod::Propfind && req.url.ends_with("/attachments/p1") {
            return Ok(WebDavResponse { status: 404, headers: BTreeMap::new(), body: vec![] });
        }
        self.0.execute(req)
    }
}

/// 子目录的 404 不能成为缺件证据。
#[test]
fn strict_inventory_rejects_disappearing_subdirectory() {
    let opts = MockWebDav::default_options();
    let mut dav = GoneFolder(MockWebDav::default());
    dav.0.seed_file(BOOK, b"correct PDF".to_vec());
    assert!(walk_remote_assets(&mut dav, &opts, true, None).unwrap().is_none());
}
