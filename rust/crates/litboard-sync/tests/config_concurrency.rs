//! 用内存 WebDAV 模拟多设备同时创建和更新便携配置。

mod common;
use common::MockWebDav;
use litboard_sync::{PortableConfigPayload, SyncError, WebDavMethod, WebDavRequest,
    WebDavResponse, WebDavTransport, sync_portable_config};
use std::collections::BTreeSet;

const PATH: &str = "/dav/LitBoard/config/litboard-config.enc";

#[derive(Default)]
struct Race {
    dav: MockWebDav,
    interfere: bool,
    omit_etag: bool,
    writes: usize,
}

impl WebDavTransport for Race {
    /// 在客户端读到旧版本后抢先更新云端。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let read = req.method == WebDavMethod::Get && req.url.ends_with(PATH);
        self.writes += usize::from(req.method == WebDavMethod::Put);
        let mut result = self.dav.execute(req)?;
        if read && self.omit_etag { result.headers.remove("etag"); }
        if read && std::mem::take(&mut self.interfere) {
            self.dav.seed_file(PATH, b"newer remote version".to_vec());
        }
        Ok(result)
    }
}

/// 同步不含任何真实凭据的模拟配置。
fn sync(server: &mut Race, updated_at: i64) -> Result<Option<PortableConfigPayload>, SyncError> {
    let config = PortableConfigPayload {
        updated_at, translator_model: format!("model-{updated_at}"), ..Default::default()
    };
    sync_portable_config(server, &MockWebDav::default_options(), "test", &config, &mut BTreeSet::new())
}

/// 另一台设备已先写入，此时不可无条件覆盖。
#[test]
fn concurrent_config_create_and_replace_are_rejected() {
    for (existing, omit_etag) in [(false, false), (true, false), (true, true)] {
        let mut server = Race { omit_etag, ..Default::default() };
        if existing { sync(&mut server, 1).unwrap(); }
        server.interfere = true;
        assert!(matches!(sync(&mut server, 2), Err(SyncError::RemoteChanged(_))));
        assert_eq!(server.dav.files[PATH].body, b"newer remote version");
    }
}

/// 相同配置零写入，正常更新仅写一次。
#[test]
fn unchanged_config_needs_no_upload() {
    let mut server = Race::default();
    sync(&mut server, 1).unwrap();
    sync(&mut server, 1).unwrap();
    assert_eq!(server.writes, 1);
    sync(&mut server, 2).unwrap();
    assert_eq!(server.writes, 2);
}

/// 旧向量服务字段不会随扩展字段往返，其余未知设置仍兼容。
#[test]
fn retired_embedding_options_do_not_travel_with_portable_settings() {
    let source = serde_json::json!({
        "embedProvider":"removed", "embedBaseUrl":"https://example.invalid",
        "embedModel":"retired", "embedApiKey":"must-not-travel",
        "newerSetting":"untouched", "translatorTarget":"zh",
        "tinyfishApiKey":"old-secret", "webSearchEnabled":true
    });
    let mut data: PortableConfigPayload = serde_json::from_value(source).unwrap();
    let current = serde_json::to_value(&data).unwrap();
    assert!(!data.extra.contains_key("embedApiKey"));
    assert!(current.get("tinyfishApiKey").is_none() && current.get("webSearchEnabled").is_none());
    assert_eq!(current["newerSetting"], "untouched");
    assert_eq!(current["translatorTarget"], "zh");
    assert!(!current.as_object().unwrap().keys().any(|k| k.starts_with("embed")));
    data.extra.insert("embedApiKey".into(), "must-not-travel".into());
    assert!(!serde_json::to_string(&data).unwrap().contains("must-not-travel"));
}
