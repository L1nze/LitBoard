//! 扩展桥接业务后端抽象与内存实现：文献查重、收藏入库、PDF 挂接与文件夹树。

#[path = "bookmark.rs"]
mod bookmark;
pub use bookmark::{matches_doi, merge_bookmark};

pub use crate::models::{
    BridgeAttachResponse, BridgeCheckRequest, BridgeCheckResponse, BridgeFolderItem,
    BridgeSaveRequest, BridgeSaveResponse, clean_doi, decode_base64_pdf, is_valid_pdf_bytes,
    normalize_title,
};
use litboard_protocol::{AttachmentSnapshot, FolderSnapshot, PaperSnapshot};
use litboard_types::{AttachmentId, PaperId};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

/// 桥接业务后端抽象 trait（可挂接 `litboard-library` / SQLite 或内存实现）。
pub trait BridgeBackend: Send + Sync {
    /// 返回活跃文件夹树与当前选中文件夹 ID。
    fn list_folders(&self) -> (Vec<BridgeFolderItem>, String);
    /// 按准确 DOI 或无 DOI 的唯一标题查重。
    fn check_duplicate(&self, req: &BridgeCheckRequest) -> BridgeCheckResponse;
    /// 保存或去重合并文献。
    fn save_paper(&self, req: &BridgeSaveRequest) -> Result<BridgeSaveResponse, String>;
    /// 将已校验的 PDF 字节挂接到目标文献。
    fn attach_pdf(&self, paper_id: &str, file_name: &str, bytes: &[u8]) -> BridgeAttachResponse;
}

/// 线程安全的内存桥接后端（支持可选临时目录落盘 PDF 附件）。
#[derive(Debug, Default)]
pub struct MemoryBridgeBackend {
    state: Mutex<MemoryState>,
    download_dir: Option<PathBuf>,
}

#[derive(Debug, Default)]
struct MemoryState {
    papers: Vec<PaperSnapshot>,
    folders: Vec<FolderSnapshot>,
    current_folder_id: String,
    next_seq: u64,
}

impl MemoryBridgeBackend {
    /// 创建纯内存后端。
    pub fn new() -> Self {
        Self::default()
    }

    /// 配置 PDF 附件落盘目录（通常为测试临时目录）。
    pub fn with_download_dir(mut self, dir: PathBuf) -> Self {
        self.download_dir = Some(dir);
        self
    }

    /// 预置文件夹与当前选中目录。
    pub fn seed_folders(&self, folders: Vec<FolderSnapshot>, current_id: impl Into<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.folders = folders;
            guard.current_folder_id = current_id.into();
        }
    }

    /// 返回当前库内所有文献快照副本（供测试断言）。
    pub fn papers(&self) -> Vec<PaperSnapshot> {
        self.state.lock().map(|g| g.papers.clone()).unwrap_or_default()
    }
}

impl BridgeBackend for MemoryBridgeBackend {
    fn list_folders(&self) -> (Vec<BridgeFolderItem>, String) {
        let Ok(guard) = self.state.lock() else {
            return (Vec::new(), String::new());
        };
        let mut out = Vec::new();
        let mut visited = std::collections::HashSet::new();
        walk_folders(&guard.folders, "", 0, &mut visited, &mut out);
        let cur = if guard.folders.iter().any(|f| f.id == guard.current_folder_id && f.deleted_at.is_none()) {
            guard.current_folder_id.clone()
        } else {
            String::new()
        };
        (out, cur)
    }

    fn check_duplicate(&self, req: &BridgeCheckRequest) -> BridgeCheckResponse {
        let Ok(guard) = self.state.lock() else {
            return empty_check_resp();
        };
        find_duplicate(&guard.papers, &clean_doi(&req.doi), &req.title)
            .map(|(i, by)| matched_check_resp(&guard.papers[i], by))
            .unwrap_or_else(empty_check_resp)
    }

    /// 按文献身份补缺并保留活跃目录归属。
    fn save_paper(&self, req: &BridgeSaveRequest) -> Result<BridgeSaveResponse, String> {
        let doi = clean_doi(&req.doi);
        if doi.is_empty() && req.title.trim().is_empty() { return Err("缺少标题或 DOI".into()); }
        let mut guard = self.state.lock().map_err(|_| "内部状态锁定失败".to_owned())?;
        let mut req = req.clone();
        if !folder_is_active(&guard.folders, &req.folder_id) { req.folder_id.clear(); }
        if let Some((i, _)) = find_duplicate(&guard.papers, &doi, &req.title) {
            let existing = &mut guard.papers[i];
            merge_bookmark(existing, &req);
            req.merge_folder(existing);
            return Ok(BridgeSaveResponse::duplicate(existing));
        }
        guard.next_seq += 1;
        let id = format!("p_bridge_{}", guard.next_seq);
        let paper = build_saved_paper(&id, &doi, &req)?;
        let title = paper.title.clone();
        guard.papers.push(paper);
        Ok(BridgeSaveResponse {
            ok: true, id, title, duplicated: false, pdf_attached: false,
            enrich_pending: !doi.is_empty() && req.authors.is_empty(),
        })
    }

    fn attach_pdf(&self, paper_id: &str, file_name: &str, bytes: &[u8]) -> BridgeAttachResponse {
        if !is_valid_pdf_bytes(bytes) {
            return BridgeAttachResponse { ok: false, attached: false, error: Some("PDF 字节无效".into()) };
        }
        let Ok(mut guard) = self.state.lock() else {
            return BridgeAttachResponse { ok: false, attached: false, error: Some("内部状态异常".into()) };
        };
        let Some(paper) = guard.papers.iter_mut().find(|p| p.id.as_str() == paper_id && p.deleted_at.is_none()) else {
            return BridgeAttachResponse { ok: false, attached: false, error: Some("文献不存在".into()) };
        };
        let safe_name = if file_name.trim().is_empty() { format!("litboard-{paper_id}.pdf") } else { file_name.trim().to_owned() };
        let path_str = persist_pdf_if_configured(&self.download_dir, paper_id, &safe_name, bytes);
        if let Ok(att_id) = AttachmentId::new(format!("at_bridge_{paper_id}")) {
            paper.attachments.insert(0, AttachmentSnapshot {
                id: att_id,
                kind: "pdf".into(),
                file_name: safe_name.clone(),
                path: path_str.clone(),
                fingerprint: String::new(),
                cloud_name: String::new(),
                sync_signature: String::new(), source_library_id: String::new(),
                zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 0,
            });
        }
        paper.pdf_path = path_str;
        paper.pdf_file_name = safe_name;
        BridgeAttachResponse { ok: true, attached: true, error: None }
    }
}

fn empty_check_resp() -> BridgeCheckResponse {
    BridgeCheckResponse { ok: true, exists: false, paper_id: None, matched_by: None, pdf_attached: false }
}

fn persist_pdf_if_configured(dir: &Option<PathBuf>, paper_id: &str, name: &str, bytes: &[u8]) -> String {
    let Some(root) = dir else {
        return format!("memory://{paper_id}/{name}");
    };
    let _ = fs::create_dir_all(root);
    let target = root.join(format!("{paper_id}.pdf"));
    let _ = fs::write(&target, bytes);
    target.to_string_lossy().into_owned()
}

fn walk_folders(
    all: &[FolderSnapshot],
    parent: &str,
    depth: usize,
    visited: &mut std::collections::HashSet<String>,
    out: &mut Vec<BridgeFolderItem>,
) {
    let mut children: Vec<&FolderSnapshot> = all
        .iter()
        .filter(|f| f.deleted_at.is_none() && f.parent_id == parent)
        .collect();
    children.sort_by_key(|f| f.sort_index);
    for folder in children {
        if !visited.insert(folder.id.clone()) {
            continue;
        }
        out.push(BridgeFolderItem {
            id: folder.id.clone(),
            name: folder.name.clone(),
            parent_id: folder.parent_id.clone(),
            depth,
        });
        walk_folders(all, &folder.id, depth + 1, visited, out);
    }
}

/// DOI 优先；标题只用于无 DOI 且唯一的活跃条目。
pub fn find_duplicate(papers: &[PaperSnapshot], doi: &str, title: &str) -> Option<(usize, &'static str)> {
    let active = papers.iter().enumerate().filter(|(_, p)| p.deleted_at.is_none());
    if !doi.is_empty() {
        return active.filter(|(_, p)| matches_doi(p, doi)).map(|(i, _)| (i, "doi")).next();
    }
    let title = normalize_title(title);
    if title.is_empty() { return None; }
    let mut matches = active.filter(|(_, p)| clean_doi(&p.doi).is_empty() && normalize_title(&p.title) == title);
    let (i, _) = matches.next()?;
    matches.next().is_none().then_some((i, "title"))
}

/// 校验目标目录存在且未删除。
pub fn folder_is_active(folders: &[FolderSnapshot], id: &str) -> bool {
    !id.is_empty() && folders.iter().any(|folder| folder.id == id && folder.deleted_at.is_none())
}

impl BridgeSaveRequest {
    /// 重复收藏仅追加尚未归入的目标文件夹。
    pub fn merge_folder(&self, paper: &mut PaperSnapshot) -> bool {
        if self.folder_id.trim().is_empty() || paper.folder_ids.contains(&self.folder_id) {
            return false;
        }
        paper.folder_ids.push(self.folder_id.clone());
        true
    }
}

impl BridgeSaveResponse {
    /// 重复命中仅返回已有快照的标识和状态。
    pub fn duplicate(paper: &PaperSnapshot) -> Self {
        Self {
            ok: true, id: paper.id.as_str().to_owned(), title: paper.title.clone(),
            duplicated: true, pdf_attached: has_pdf(paper), enrich_pending: false,
        }
    }
}

fn matched_check_resp(paper: &PaperSnapshot, matched_by: &str) -> BridgeCheckResponse {
    BridgeCheckResponse {
        ok: true,
        exists: true,
        paper_id: Some(paper.id.as_str().to_owned()),
        matched_by: Some(matched_by.to_owned()),
        pdf_attached: has_pdf(paper),
    }
}

fn has_pdf(paper: &PaperSnapshot) -> bool {
    !paper.pdf_path.is_empty() || paper.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty())
}

/// 将扩展字段映射到库内题录。
pub fn build_saved_paper(id_str: &str, doi: &str, req: &BridgeSaveRequest) -> Result<PaperSnapshot, String> {
    let id = PaperId::new(id_str).map_err(|e| e.to_string())?;
    let title = if req.title.trim().is_empty() { doi } else { req.title.trim() };
    let folder_ids: Vec<&str> = if req.folder_id.is_empty() { Vec::new() } else { vec![req.folder_id.as_str()] };
    serde_json::from_value(serde_json::json!({
        "id": id, "key": id_str, "title": title, "authors": req.authors,
        "date": if req.date.is_empty() { req.year.map(|y| y.to_string()).unwrap_or_default() } else { req.date.clone() },
        "entryType": if req.entry_type.trim().is_empty() { "article" } else { &req.entry_type },
        "sourceType": req.source_type, "publisher": req.publisher, "isbn": req.isbn,
        "language": req.language, "volume": req.volume, "issue": req.issue,
        "pages": req.pages, "issn": req.issn, "year": req.year, "venue": req.venue,
        "doi": doi, "url": req.url, "oaUrl": bookmark::oa_url(&req.oa_url),
        "abstract": req.abstract_text, "sourceMeta": bookmark::source_meta(req),
        "bibtexExtra": bookmark::bibtex_extra(req), "folderIds": folder_ids, "tags": req.tags,
    })).map_err(|e| e.to_string())
}
