//! 内存模拟 WebDAV 服务器与同步测试夹具。

#![allow(dead_code)]

use litboard_protocol::{
    AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, PaperSnapshot,
    WorkspaceSnapshot,
};
use litboard_sync::{
    PacingProfile, SyncError, WebDavMethod, WebDavOptions, WebDavRequest, WebDavResponse,
    WebDavTransport,
};
use litboard_types::{AttachmentId, PaperId};
use std::collections::{BTreeMap, BTreeSet};

/// 内存 WebDAV 节点（文件及 ETag）。
#[derive(Debug, Clone)]
pub struct StoredObject {
    /// 对象字节内容。
    pub body: Vec<u8>,
    /// 强 ETag。
    pub etag: String,
}

/// 内存 WebDAV 模拟器。
#[derive(Debug, Default)]
pub struct MockWebDav {
    /// 路径到对象映射。
    pub files: BTreeMap<String, StoredObject>,
    /// 已创建的目录集合。
    pub dirs: BTreeSet<String>,
    /// 覆盖 HEAD 状态码以模拟 403/405/501 回退。
    pub head_override_status: Option<u16>,
    /// 是否模拟服务端不支持 COPY。
    pub copy_unsupported: bool,
    /// 自增 ETag 序号。
    pub etag_seq: u64,
    /// 是否在首次 MOVE 后模拟并发修改云端库。
    pub mutate_library_after_first_move: bool,
    /// MOVE 计数器。
    pub move_count: usize,
}

impl MockWebDav {
    /// 构造默认测试配置。
    pub fn default_options() -> WebDavOptions {
        WebDavOptions {
            folder_url: "https://dav.example.test/dav/LitBoard".into(),
            file_url: "https://dav.example.test/dav/LitBoard/litboard-library.json".into(),
            attachments_url: "https://dav.example.test/dav/LitBoard/attachments".into(),
            headers: BTreeMap::new(),
            pacing: PacingProfile::Unlimited,
        }
    }

    /// 向内存服务端写入对象并返回强 ETag。
    pub fn seed_file(&mut self, path: &str, body: Vec<u8>) -> String {
        self.etag_seq += 1;
        let etag = format!("\"etag-{}\"", self.etag_seq);
        let norm = normalize_path(path);
        self.ensure_parent_dirs(&norm);
        self.files.insert(norm, StoredObject { body, etag: etag.clone() });
        etag
    }

    fn ensure_parent_dirs(&mut self, path: &str) {
        let mut cur = path;
        while let Some(idx) = cur.rfind('/') {
            let parent = &cur[..idx];
            if parent.is_empty() { break; }
            self.dirs.insert(parent.to_owned());
            cur = parent;
        }
    }

    fn handle_put(&mut self, path: &str, req: &WebDavRequest) -> WebDavResponse {
        if req.headers.get("If-None-Match").map(String::as_str) == Some("*") && self.files.contains_key(path) {
            return empty_resp(412);
        }
        if let Some(expected) = req.headers.get("If-Match")
            && !self.files.get(path).is_some_and(|o| o.etag == *expected)
        {
            return empty_resp(412);
        }
        let etag = self.seed_file(path, req.body.clone());
        ok_resp(201, Vec::new(), Some(&etag))
    }

    fn handle_move(&mut self, src: &str, req: &WebDavRequest) -> WebDavResponse {
        let Some(dst) = req.headers.get("Destination").map(|u| normalize_path(u)) else { return empty_resp(400); };
        if req.headers.get("Overwrite").map(String::as_str) == Some("F") && self.files.contains_key(&dst) {
            return empty_resp(412);
        }
        let Some(obj) = self.files.remove(src) else { return empty_resp(404); };
        self.ensure_parent_dirs(&dst);
        self.files.insert(dst, obj);
        self.move_count += 1;
        if self.mutate_library_after_first_move && self.move_count == 1 {
            let lib = "/dav/LitBoard/litboard-library.json";
            if let Some(existing) = self.files.get(lib).cloned() {
                let _ = self.seed_file(lib, existing.body);
            }
        }
        empty_resp(201)
    }

    /// 生成单层目录的模拟 PROPFIND XML 响应。
    fn handle_propfind(&self, dir_path: &str) -> WebDavResponse {
        let prefix = format!("{}/", dir_path.trim_end_matches('/'));
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><d:multistatus xmlns:d=\"DAV:\">");
        xml.push_str(&prop_entry(dir_path, true, "", None));
        for dir in &self.dirs {
            if let Some(rest) = dir.strip_prefix(&prefix) && !rest.is_empty() && !rest.contains('/') {
                xml.push_str(&prop_entry(dir, true, "", None));
            }
        }
        for (path, obj) in &self.files {
            if let Some(rest) = path.strip_prefix(&prefix) && !rest.is_empty() && !rest.contains('/') {
                xml.push_str(&prop_entry(path, false, &obj.etag, Some(obj.body.len())));
            }
        }
        xml.push_str("</d:multistatus>");
        ok_resp(207, xml.into_bytes(), None)
    }
}

impl WebDavTransport for MockWebDav {
    /// 执行单次模拟 WebDAV 请求并返回响应。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let path = normalize_path(&req.url);
        let resp = match req.method {
            WebDavMethod::Get => self.files.get(&path).map_or_else(|| empty_resp(404), |o| ok_resp(200, o.body.clone(), Some(&o.etag))),
            WebDavMethod::Head => self.head_override_status.map_or_else(
                || self.files.get(&path).map_or_else(|| empty_resp(404), |o| {
                    let mut r = ok_resp(200, Vec::new(), Some(&o.etag));
                    r.headers.insert("content-length".into(), o.body.len().to_string());
                    r
                }),
                empty_resp,
            ),
            WebDavMethod::Put => self.handle_put(&path, &req),
            WebDavMethod::Propfind => self.handle_propfind(&path),
            WebDavMethod::Mkcol => empty_resp(if self.dirs.insert(path) { 201 } else { 405 }),
            WebDavMethod::Copy => {
                if self.copy_unsupported { empty_resp(405) }
                else if let (Some(dst), Some(obj)) = (req.headers.get("Destination").map(|u| normalize_path(u)), self.files.get(&path).cloned()) {
                    let etag = self.seed_file(&dst, obj.body);
                    ok_resp(201, Vec::new(), Some(&etag))
                } else { empty_resp(404) }
            }
            WebDavMethod::Move => self.handle_move(&path, &req),
            WebDavMethod::Delete => empty_resp(if self.files.remove(&path).is_some() { 204 } else { 404 }),
        };
        Ok(resp)
    }
}

/// 构造含附件与截图批注的示例文献。
pub fn sample_paper(id: &str, title: &str, updated_at: i64) -> PaperSnapshot {
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": PaperId::new(id).expect("id"),
        "key": format!("{id}_key"),
        "title": title,
        "authors": ["Alice"],
        "year": 2025,
        "venue": "Systems",
        "pdfFileName": "a.pdf",
        "pdfPath": "/local/a.pdf",
        "pdfCloudName": "p1/a.pdf",
        "pdfSyncSignature": "sig-local",
        "addedAt": 100,
        "updatedAt": updated_at
    }))
    .expect("sample paper");
    paper.attachments.push(AttachmentSnapshot {
        id: AttachmentId::new("att1").expect("att"), kind: "pdf".into(), file_name: "a.pdf".into(),
        path: "/local/a.pdf".into(), fingerprint: String::new(), cloud_name: "p1/a.pdf".into(),
        sync_signature: "sig-local".into(), source_library_id: String::new(), zotero_key: None,
        cloud_hash: Some("hash1".into()), cloud_size: Some(Some(1024)), added_at: 100,
    });
    paper.pdf_annotations.push(AnnotationSnapshot {
        id: "snap1".into(), kind: "snapshot".into(), color: "#ff0".into(), attachment_id: "att1".into(),
        tags: Vec::new(), text: String::new(), comment: String::new(),
        position: AnnotationPositionSnapshot { page_index: Some(0), rects: Vec::new(), cfi: None, text_anchor: None, points: None },
        created_at: 100, updated_at: 100, source_library_id: None, zotero_key: None,
        image_path: Some("/local/snap1.png".into()), cloud_name: Some("snaps/snap1.png".into()),
        cloud_hash: Some("hsnap".into()), cloud_size: Some(Some(512)), source_status: None,
    });
    paper
}

/// 构造仅含文献列表的工作区快照。
pub fn ws_with_papers(papers: Vec<PaperSnapshot>) -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers, notes: Vec::new(), folders: Vec::new(), saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(), tag_color_records: Vec::new(),
    }
}

/// 构造单条模拟 PROPFIND 节点。
fn prop_entry(href: &str, is_dir: bool, etag: &str, size: Option<usize>) -> String {
    let rt = if is_dir { "<d:collection/>" } else { "" };
    let len = size.map(|n| format!("<d:getcontentlength>{n}</d:getcontentlength>")).unwrap_or_default();
    format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{rt}</d:resourcetype><d:getetag>{etag}</d:getetag>{len}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
}

fn normalize_path(url: &str) -> String {
    url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or(url).trim_end_matches('/').to_owned()
}

fn ok_resp(status: u16, body: Vec<u8>, etag: Option<&str>) -> WebDavResponse {
    let mut headers = BTreeMap::new();
    if let Some(e) = etag { headers.insert("etag".into(), e.to_owned()); }
    WebDavResponse { status, headers, body }
}

fn empty_resp(status: u16) -> WebDavResponse {
    WebDavResponse { status, headers: BTreeMap::new(), body: Vec::new() }
}
