//! 设置页云端核对使用内存服务器验证统计与只读请求。

#[path = "../../litboard-sync/tests/common/mod.rs"]
mod common;

use common::MockWebDav;
use litboard_app::settings_webdav::{WebDavSyncEnv, inspect_remote_summary};
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use serde_json::{Value, json};
use std::path::Path;

const LIBRARY: &str = "/dav/LitBoard/litboard-library.json";
const ASSETS: &str = "/dav/LitBoard/attachments";

/// 有效题录与唯一对象计数可从设置页核对。
#[test]
fn remote_inspect_counts_live_records_and_compares_assets() {
    let (mut dav, etag) = seeded_remote(Some(complete_catalog()));
    dav.seed_file(&format!("{ASSETS}/shared.pdf"), vec![1]);
    dav.seed_file(&format!("{ASSETS}/note.png"), vec![2]);
    dav.seed_file(&format!("{ASSETS}/deleted.pdf"), vec![3]);
    let (summary, requests) = inspect(dav, None);
    assert!(summary.contains(&format!("云端：2 篇文献 / 1 条笔记 / 附件 3 个（ETag: {etag}）")));
    assert!(summary.contains("附件登记 2 个（缺失 1 个）"));
    assert!(summary.contains("缺失对象 2 个 / 孤立对象 1 个"));
    assert_eq!(requests, [WebDavMethod::Get, WebDavMethod::Propfind]);
}

/// 清单缺失或不完整时保留登记数量。
#[test]
fn remote_inspect_marks_unsupported_and_incomplete_listings_unknown() {
    for status in [403, 409, 207] {
        let (dav, _) = seeded_remote(Some(complete_catalog()));
        let (summary, requests) = inspect(dav, Some(status));
        assert!(summary.contains("附件 未知"));
        assert!(summary.contains("附件登记 2 个（缺失 未知）"));
        assert!(summary.contains("缺失对象 未知 / 孤立对象 未知"));
        assert_eq!(requests, [WebDavMethod::Get, WebDavMethod::Propfind]);
    }
}

/// 缺库和旧库缺字段均不推断孤立对象。
#[test]
fn remote_inspect_does_not_infer_orphans_from_absent_collections() {
    for library in [None, Some(json!({"syncVersion": 3, "papers": []}))] {
        let (mut dav, _) = seeded_remote(library);
        dav.seed_file(&format!("{ASSETS}/old.pdf"), vec![1]);
        let (summary, _) = inspect(dav, None);
        assert!(summary.contains("附件 1 个"));
        assert!(summary.contains("笔记数量未知"));
        assert!(summary.contains("孤立对象 未知"));
    }
}

/// 构造带旧字段、重复登记和墓碑的题录。
fn complete_catalog() -> Value {
    json!({"syncVersion":6, "papers":[
        {"id":"p1","title":"Current","attachments":[
            {"id":"a1","kind":"pdf","cloudName":"shared.pdf"},
            {"id":"a2","kind":"pdf","cloudName":"shared.pdf"},
            {"id":"a3","kind":"pdf"}],
            "pdfAnnotations":[{"id":"snap","type":"snapshot","color":"#112233","position":{},
                "createdAt":1,"updatedAt":1,"cloudName":"snapshot.png"}]},
        {"id":"p2","title":"Legacy","pdfCloudName":"missing.pdf"},
        {"id":"deleted","title":"Deleted","deletedAt":7,"pdfCloudName":"deleted.pdf"}],
        "notes":[{"id":"note","paperId":"p1","createdAt":1,"updatedAt":1,
            "assets":[{"fileName":"note.png","cloudName":"note.png","addedAt":1}]},
            {"id":"deleted-note","createdAt":1,"updatedAt":7,"deletedAt":7,
                "assets":[{"fileName":"old.png","cloudName":"old.png","addedAt":1}]}]})
}

/// 仅向隔离目录写入请求节流状态。
fn inspect(dav: MockWebDav, listing_status: Option<u16>) -> (String, Vec<WebDavMethod>) {
    let temp = tempfile::tempdir().unwrap();
    let mut methods = Vec::new();
    let transport = ReadOnly { dav, methods: &mut methods, listing_status };
    let text = inspect_remote_summary(transport, &env(temp.path())).unwrap();
    (text, methods)
}

/// 生成无凭据的合成 WebDAV 环境。
fn env(config_dir: &Path) -> WebDavSyncEnv {
    WebDavSyncEnv {
        opts: MockWebDav::default_options(), base_url: "https://dav.example.test/dav".into(),
        relative_folder: "LitBoard".into(), config_dir: config_dir.into(),
        password: String::new(), portable_local: Default::default(),
        sleep_enabled: false,
    }
}

/// 初始化内存目录与可选云端库文件。
fn seeded_remote(library: Option<Value>) -> (MockWebDav, String) {
    let mut dav = MockWebDav::default();
    dav.dirs.insert(ASSETS.to_owned());
    let etag = library.map_or_else(String::new, |value| dav.seed_file(LIBRARY, value.to_string().into_bytes()));
    (dav, etag)
}

struct ReadOnly<'a> {
    dav: MockWebDav,
    methods: &'a mut Vec<WebDavMethod>,
    listing_status: Option<u16>,
}

impl WebDavTransport for ReadOnly<'_> {
    /// 阻断任何写操作并记录所有读请求。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        assert!(matches!(request.method, WebDavMethod::Get | WebDavMethod::Propfind));
        assert_eq!(request.headers.get("Cache-Control").map(String::as_str), Some("no-cache"));
        self.methods.push(request.method);
        if request.method == WebDavMethod::Propfind && let Some(status) = self.listing_status {
            return Ok(WebDavResponse { status, headers: Default::default(), body: b"<truncated".to_vec() });
        }
        self.dav.execute(request)
    }
}
