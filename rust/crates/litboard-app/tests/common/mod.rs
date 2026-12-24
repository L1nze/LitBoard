//! 设置与云同步集成测试公共辅助：内存 WebDAV 传输桩、合成 Zotero 库与离屏 PNG 导出。

use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_sync::{
    SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport, create_sync_envelope,
};
use litboard_ui::install_translations;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 生成唯一临时测试根目录。
pub fn unique_temp_dir(prefix: &str) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{stamp}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 内存 WebDAV 服务端桩（支持 GET/PUT/PROPFIND/MKCOL/MOVE 与强 ETag）。
pub struct MockWebDavServer {
    pub files: BTreeMap<String, (Vec<u8>, String)>,
    pub seq: u64,
}

impl MockWebDavServer {
    /// 用指定远端工作区初始化模拟 WebDAV 库与可选多余附件。
    pub fn with_remote(
        folder_url: &str,
        remote_ws: &litboard_model::WorkspaceSnapshot,
        extra_assets: &[(&str, &[u8])],
    ) -> Self {
        let mut files = BTreeMap::new();
        let env = create_sync_envelope(remote_ws);
        let body = serde_json::to_vec(&env).expect("env");
        files.insert(format!("{folder_url}/litboard-library.json"), (body, "\"etag-1\"".into()));
        for (idx, (name, bytes)) in extra_assets.iter().enumerate() {
            files.insert(format!("{folder_url}/attachments/{name}"), (bytes.to_vec(), format!("\"a-{idx}\"")));
        }
        Self { files, seq: 2 }
    }

    fn next_etag(&mut self) -> String {
        let e = format!("\"etag-{}\"", self.seq);
        self.seq += 1;
        e
    }
}

impl WebDavTransport for MockWebDavServer {
    /// 分发合成 WebDAV 请求。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        match req.method {
            WebDavMethod::Get => Ok(self.handle_get(&req.url)),
            WebDavMethod::Head => {
                let mut resp = self.handle_get(&req.url);
                resp.body.clear();
                Ok(resp)
            }
            WebDavMethod::Put => Ok(self.handle_put(&req)),
            WebDavMethod::Mkcol => Ok(WebDavResponse { status: 201, headers: BTreeMap::new(), body: Vec::new() }),
            WebDavMethod::Propfind => Ok(self.handle_propfind(&req.url)),
            WebDavMethod::Move => Ok(self.handle_move(&req)),
            _ => Ok(WebDavResponse { status: 200, headers: BTreeMap::new(), body: Vec::new() }),
        }
    }
}

impl MockWebDavServer {
    fn handle_get(&self, url: &str) -> WebDavResponse {
        if let Some((body, etag)) = self.files.get(url) {
            let mut headers = BTreeMap::new();
            headers.insert("etag".into(), etag.clone());
            WebDavResponse { status: 200, headers, body: body.clone() }
        } else {
            WebDavResponse { status: 404, headers: BTreeMap::new(), body: Vec::new() }
        }
    }

    fn handle_put(&mut self, req: &WebDavRequest) -> WebDavResponse {
        if let Some(expected) = req.headers.get("If-Match")
            && self.files.get(&req.url).map(|(_, e)| e.as_str()) != Some(expected.as_str())
        {
            return WebDavResponse { status: 412, headers: BTreeMap::new(), body: Vec::new() };
        }
        let etag = self.next_etag();
        self.files.insert(req.url.clone(), (req.body.clone(), etag.clone()));
        let mut headers = BTreeMap::new();
        headers.insert("etag".into(), etag);
        WebDavResponse { status: 201, headers, body: Vec::new() }
    }

    /// 返回目录自身与成功的文件类型属性。
    fn handle_propfind(&self, dir_url: &str) -> WebDavResponse {
        let prefix = format!("{}/", dir_url.trim_end_matches('/'));
        let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">"#);
        xml.push_str(&format!("<d:response><d:href>{dir_url}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"));
        for (url, (_, etag)) in &self.files {
            if let Some(rel) = url.strip_prefix(&prefix) && !rel.contains('/') {
                let path_part = url.split("dav.example.com").nth(1).unwrap_or(url);
                xml.push_str(&format!(
                    "<d:response><d:href>{path_part}</d:href><d:propstat><d:prop><d:resourcetype/><d:getetag>{etag}</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                ));
            }
        }
        xml.push_str("</d:multistatus>");
        WebDavResponse { status: 207, headers: BTreeMap::new(), body: xml.into_bytes() }
    }

    fn handle_move(&mut self, req: &WebDavRequest) -> WebDavResponse {
        let Some(dst) = req.headers.get("Destination") else {
            return WebDavResponse { status: 400, headers: BTreeMap::new(), body: Vec::new() };
        };
        if let Some(item) = self.files.remove(&req.url) {
            self.files.insert(dst.clone(), item);
            WebDavResponse { status: 201, headers: BTreeMap::new(), body: Vec::new() }
        } else {
            WebDavResponse { status: 404, headers: BTreeMap::new(), body: Vec::new() }
        }
    }
}

/// 创建最小真实 `zotero.sqlite` 数据库供 Zotero 导入集成测试使用。
#[allow(dead_code)]
pub fn create_sample_zotero_sqlite(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).expect("zotero dir");
    let db_path = dir.join("zotero.sqlite");
    let conn = Connection::open(&db_path).expect("open zotero");
    conn.execute_batch(
        "CREATE TABLE libraries (libraryID INTEGER PRIMARY KEY);
         CREATE TABLE itemTypes (itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
         CREATE TABLE items (itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT);
         CREATE TABLE fields (fieldID INTEGER PRIMARY KEY, fieldName TEXT);
         CREATE TABLE itemDataValues (valueID INTEGER PRIMARY KEY, value TEXT);
         CREATE TABLE itemData (itemID INTEGER, fieldID INTEGER, valueID INTEGER);
         CREATE TABLE deletedItems (itemID INTEGER PRIMARY KEY);
         CREATE TABLE creators (creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT, fieldMode INTEGER DEFAULT 0);
         CREATE TABLE itemCreators (itemID INTEGER, creatorID INTEGER, orderIndex INTEGER);
         CREATE TABLE itemAttachments (itemID INTEGER, parentItemID INTEGER, contentType TEXT, path TEXT);
         CREATE TABLE itemAnnotations (itemID INTEGER, parentItemID INTEGER, type TEXT, color TEXT, text TEXT, comment TEXT, pageLabel TEXT);
         CREATE TABLE itemNotes (itemID INTEGER, parentItemID INTEGER, title TEXT, note TEXT);
         INSERT INTO libraries VALUES (1);
         INSERT INTO itemTypes VALUES (1, 'journalArticle');
         INSERT INTO items VALUES (10, 1, 'ZOTKEY01');
         INSERT INTO fields VALUES (1, 'title'), (2, 'date'), (3, 'DOI');
         INSERT INTO itemDataValues VALUES (1, 'Zotero Imported Rust Paper'), (2, '2025-04-01'), (3, '10.1000/zot1');
         INSERT INTO itemData VALUES (10, 1, 1), (10, 2, 2), (10, 3, 3);
         INSERT INTO creators VALUES (1, 'Lin', 'Zhang', 0);
         INSERT INTO itemCreators VALUES (10, 1, 0);",
    ).expect("seed zotero");
    db_path
}

/// 离屏渲染当前应用窗口两帧并写出 RGBA8 PNG 截图（用于视觉目检）。
pub fn render_app_png(out_path: &Path, setup: impl FnOnce(&mut LitBoardApp)) {
    install_translations();
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).expect("png dir");
    }
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut app = LitBoardApp::with_synthetic_count(24);
    setup(&mut app);
    let mut theme = litboard_ui::theme_for_preset(app.state.view.theme_preset);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    assert!(!snap.pixels.iter().all(|&p| p == snap.pixels[0]), "rendered blank frame");
    let file = File::create(out_path).expect("create png");
    let mut enc = png::Encoder::new(BufWriter::new(file), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("header");
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    w.write_image_data(&rgba).expect("write png");
}
