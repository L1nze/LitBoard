//! 浏览器扩展桥接业务后端实现：缓存查重、目录树、PDF 落盘与 `mpsc` + `SharedWaker` 通知。

use crate::actions_library::now_millis;
use crate::live_bridge::BridgeEvent;
use crate::runner::SharedWaker;
use litboard_bridge::{
    BridgeAttachResponse, BridgeBackend, BridgeCheckRequest, BridgeCheckResponse,
    BridgeFolderItem, BridgeSaveRequest, BridgeSaveResponse, clean_doi, is_valid_pdf_bytes,
    normalize_title,
};
use litboard_model::{AttachmentSnapshot, FolderSnapshot, PaperSnapshot, normalize_paper};
use litboard_types::{AttachmentId, PaperId};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, mpsc};

/// 后台桥接线程用于即时查重与目录树查询的轻量缓存。
#[derive(Debug, Default)]
pub(crate) struct BridgeSnapshotCache {
    pub(crate) papers: Vec<PaperSnapshot>,
    pub(crate) folders: Vec<FolderSnapshot>,
    pub(crate) current_folder_id: String,
}

/// 通过 `mpsc` + `SharedWaker` 通知主线程的真实 `BridgeBackend` 实现。
pub(crate) struct ChannelBridgeBackend {
    pub(crate) cache: Arc<RwLock<BridgeSnapshotCache>>,
    pub(crate) tx: mpsc::Sender<BridgeEvent>,
    pub(crate) waker: SharedWaker,
    pub(crate) pdf_dir: PathBuf,
    pub(crate) seq: AtomicU64,
}

impl ChannelBridgeBackend {
    /// 唤醒空闲中的 CPUI 主窗口以立即消费新事件。
    fn wake_ui(&self) {
        if let Ok(guard) = self.waker.lock()
            && let Some(waker) = guard.as_ref()
        {
            waker.wake();
        }
    }
}

impl BridgeBackend for ChannelBridgeBackend {
    fn list_folders(&self) -> (Vec<BridgeFolderItem>, String) {
        let Ok(guard) = self.cache.read() else { return (Vec::new(), String::new()) };
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        walk_folders(&guard.folders, "", 0, &mut visited, &mut out);
        let cur = if guard.folders.iter().any(|f| f.id == guard.current_folder_id && f.deleted_at.is_none()) {
            guard.current_folder_id.clone()
        } else {
            String::new()
        };
        (out, cur)
    }

    fn check_duplicate(&self, req: &BridgeCheckRequest) -> BridgeCheckResponse {
        let Ok(guard) = self.cache.read() else { return empty_check_resp() };
        if let Some((paper, by)) = find_duplicate(&guard.papers, &clean_doi(&req.doi), &req.title) {
            return BridgeCheckResponse {
                ok: true, exists: true, paper_id: Some(paper.id.as_str().to_owned()),
                matched_by: Some(by.to_owned()), pdf_attached: has_pdf(paper),
            };
        }
        empty_check_resp()
    }

    fn save_paper(&self, req: &BridgeSaveRequest) -> Result<BridgeSaveResponse, String> {
        let doi = clean_doi(&req.doi);
        let title = req.title.trim();
        if doi.is_empty() && title.is_empty() {
            return Err("缺少标题或 DOI".into());
        }
        let mut guard = self.cache.write().map_err(|_| "桥接缓存锁异常".to_owned())?;
        if let Some((existing, _)) = find_duplicate(&guard.papers, &doi, title) {
            return Ok(BridgeSaveResponse {
                ok: true, id: existing.id.as_str().to_owned(), title: existing.title.clone(),
                duplicated: true, pdf_attached: has_pdf(existing), enrich_pending: false,
            });
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let id_str = format!("p_bridge_{}_{}", now_millis(), seq);
        let paper = build_paper_snapshot(&id_str, &doi, req)?;
        let title_out = paper.title.clone();
        guard.papers.push(paper.clone());
        drop(guard);
        let _ = self.tx.send(BridgeEvent::SavePaper(Box::new(paper)));
        self.wake_ui();
        Ok(BridgeSaveResponse {
            ok: true, id: id_str, title: title_out, duplicated: false,
            pdf_attached: false, enrich_pending: !doi.is_empty() && req.authors.is_empty(),
        })
    }

    fn attach_pdf(&self, paper_id: &str, file_name: &str, bytes: &[u8]) -> BridgeAttachResponse {
        if !is_valid_pdf_bytes(bytes) {
            return BridgeAttachResponse { ok: false, attached: false, error: Some("PDF 字节无效".into()) };
        }
        let safe_name = if file_name.trim().is_empty() {
            format!("litboard-{paper_id}.pdf")
        } else {
            file_name.trim().to_owned()
        };
        let _ = fs::create_dir_all(&self.pdf_dir);
        let target = self.pdf_dir.join(format!("{paper_id}.pdf"));
        if let Err(e) = fs::write(&target, bytes) {
            return BridgeAttachResponse { ok: false, attached: false, error: Some(format!("写入 PDF 失败：{e}")) };
        }
        let path_str = target.to_string_lossy().into_owned();
        if let Ok(mut guard) = self.cache.write()
            && let Some(p) = guard.papers.iter_mut().find(|p| p.id.as_str() == paper_id && p.deleted_at.is_none())
        {
            apply_pdf_to_paper(p, &safe_name, &path_str);
        }
        let _ = self.tx.send(BridgeEvent::AttachPdf {
            paper_id: paper_id.to_owned(), file_name: safe_name, path: path_str,
        });
        self.wake_ui();
        BridgeAttachResponse { ok: true, attached: true, error: None }
    }
}

/// 将已落盘 PDF 路径挂接到文献快照。
pub(crate) fn apply_pdf_to_paper(paper: &mut PaperSnapshot, file_name: &str, path: &str) {
    if let Ok(att_id) = AttachmentId::new(format!("at_bridge_{}_{}", paper.id.as_str(), now_millis())) {
        paper.attachments.insert(0, AttachmentSnapshot {
            id: att_id, kind: "pdf".into(), file_name: file_name.to_owned(), path: path.to_owned(),
            fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(),
            source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None,
            added_at: now_millis(),
        });
    }
    paper.pdf_path = path.to_owned();
    paper.pdf_file_name = file_name.to_owned();
    paper.updated_at = now_millis();
}

/// 构造未命中查重的默认响应。
fn empty_check_resp() -> BridgeCheckResponse {
    BridgeCheckResponse { ok: true, exists: false, paper_id: None, matched_by: None, pdf_attached: false }
}

/// 判断文献是否已挂接 PDF 附件。
fn has_pdf(p: &PaperSnapshot) -> bool {
    !p.pdf_path.is_empty() || p.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty())
}

/// 按 DOI 或规范化标题在缓存中查重。
fn find_duplicate<'a>(
    papers: &'a [PaperSnapshot], doi: &str, title: &str,
) -> Option<(&'a PaperSnapshot, &'static str)> {
    if !doi.is_empty()
        && let Some(p) = papers.iter().find(|p| p.deleted_at.is_none() && clean_doi(&p.doi).eq_ignore_ascii_case(doi))
    {
        return Some((p, "doi"));
    }
    let norm = normalize_title(title);
    if !norm.is_empty()
        && let Some(p) = papers.iter().find(|p| p.deleted_at.is_none() && normalize_title(&p.title) == norm)
    {
        return Some((p, "title"));
    }
    None
}

/// 深度优先遍历活跃文件夹树并扁平化输出。
fn walk_folders(
    all: &[FolderSnapshot], parent: &str, depth: usize,
    visited: &mut HashSet<String>, out: &mut Vec<BridgeFolderItem>,
) {
    let mut children: Vec<&FolderSnapshot> =
        all.iter().filter(|f| f.deleted_at.is_none() && f.parent_id == parent).collect();
    children.sort_by_key(|f| f.sort_index);
    for folder in children {
        if visited.insert(folder.id.clone()) {
            out.push(BridgeFolderItem {
                id: folder.id.clone(), name: folder.name.clone(), parent_id: folder.parent_id.clone(), depth,
            });
            walk_folders(all, &folder.id, depth + 1, visited, out);
        }
    }
}

/// 将浏览器扩展请求转换为规范化 `PaperSnapshot`。
fn build_paper_snapshot(id_str: &str, doi: &str, req: &BridgeSaveRequest) -> Result<PaperSnapshot, String> {
    let id = PaperId::new(id_str).map_err(|e| e.to_string())?;
    let now = now_millis();
    let title = if req.title.trim().is_empty() { doi } else { req.title.trim() };
    let folder_ids: Vec<&str> = if req.folder_id.is_empty() { Vec::new() } else { vec![req.folder_id.as_str()] };
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({
        "id": id, "key": id_str, "title": title, "authors": req.authors,
        "date": req.year.map(|y| y.to_string()).unwrap_or_default(), "year": req.year,
        "venue": req.venue, "doi": doi, "url": req.url, "abstract": req.abstract_text,
        "folderIds": folder_ids, "tags": req.tags, "addedAt": now, "updatedAt": now
    }))
    .map_err(|e| e.to_string())?;
    normalize_paper(&mut paper);
    Ok(paper)
}
