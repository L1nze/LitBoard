//! 浏览器扩展桥接业务后端实现：缓存查重、目录树、PDF 落盘与 `mpsc` + `SharedWaker` 通知。

use crate::actions_library::now_millis;
use crate::live_bridge::BridgeEvent;
use crate::runner::SharedWaker;
use litboard_bridge::{
    BridgeAttachResponse, BridgeBackend, BridgeCheckRequest, BridgeCheckResponse,
    BridgeFolderItem, BridgeSaveRequest, BridgeSaveResponse, clean_doi, is_valid_pdf_bytes,
    backend::{find_duplicate, folder_is_active, matches_doi, merge_bookmark},
};
use litboard_model::{AttachmentSnapshot, FolderSnapshot, PaperSnapshot, normalize_paper};
use crate::pdf_direct_import::{build_attachment_snap, sanitize_item_dir_name, sha256_hex, store_document_bytes};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, mpsc};

/// 后台桥接线程用于即时查重与目录树查询的轻量缓存。
#[derive(Debug, Default)]
pub(crate) struct BridgeSnapshotCache {
    pub(crate) papers: Vec<PaperSnapshot>,
    pub(crate) pending: HashSet<litboard_types::PaperId>,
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
        if let Some((i, by)) = find_duplicate(&guard.papers, &clean_doi(&req.doi), &req.title) {
            let paper = &guard.papers[i];
            return BridgeCheckResponse {
                ok: true, exists: true, paper_id: Some(paper.id.as_str().to_owned()),
                matched_by: Some(by.to_owned()), pdf_attached: has_pdf(paper),
            };
        }
        empty_check_resp()
    }

    /// 查重并按顺序提交新条目或重复采集。
    fn save_paper(&self, req: &BridgeSaveRequest) -> Result<BridgeSaveResponse, String> {
        let doi = clean_doi(&req.doi);
        if doi.is_empty() && req.title.trim().is_empty() { return Err("缺少标题或 DOI".into()); }
        let mut guard = self.cache.write().map_err(|_| "桥接缓存锁异常".to_owned())?;
        let mut req = req.clone();
        if !folder_is_active(&guard.folders, &req.folder_id) { req.folder_id.clear(); }
        let result = if let Some((i, _)) = find_duplicate(&guard.papers, &doi, &req.title) {
            self.repeat_bookmark(&mut guard.papers[i], req)
        } else {
            self.new_bookmark(&mut guard, &doi, req)
        };
        drop(guard);
        self.wake_ui();
        result
    }

    /// 扩展先核实目标，按指纹保存并交给主线程挂接。
    fn attach_pdf(&self, paper_id: &str, file_name: &str, bytes: &[u8]) -> BridgeAttachResponse {
        let error = self.save_pdf(paper_id, file_name, bytes).err();
        BridgeAttachResponse { ok: error.is_none(), attached: error.is_none(), error }
    }
}

impl ChannelBridgeBackend {
    /// 先登记入库事件，再发布缓存与补全请求。
    fn new_bookmark(&self, cache: &mut BridgeSnapshotCache, doi: &str, req: BridgeSaveRequest)
        -> Result<BridgeSaveResponse, String> {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("p_bridge_{}_{}", now_millis(), seq);
        let paper = build_paper_snapshot(&id, doi, &req)?;
        let title = paper.title.clone();
        self.tx.send(BridgeEvent::SavePaper(Box::new(paper.clone()))).map_err(|_| "无法提交文献")?;
        let enrich_pending = needs_background(&paper, &req);
        if enrich_pending { self.queue_supplement(&id, req)?; }
        cache.pending.insert(paper.id.clone());
        cache.papers.push(paper);
        Ok(BridgeSaveResponse { ok: true, id, title, duplicated: false, pdf_attached: false, enrich_pending })
    }

    /// 主线程重验当前身份与字段，再提交题录补缺。
    fn repeat_bookmark(&self, paper: &mut PaperSnapshot, req: BridgeSaveRequest)
        -> Result<BridgeSaveResponse, String> {
        let mut candidate = paper.clone();
        let changed = merge_bookmark(&mut candidate, &req) | req.merge_folder(&mut candidate);
        let mut response = BridgeSaveResponse::duplicate(paper);
        response.enrich_pending = needs_background(&candidate, &req);
        if changed || response.enrich_pending { self.queue_supplement(&response.id, req)?; }
        *paper = candidate;
        Ok(response)
    }

    /// 提交操作数据，避免拿快照覆盖用户编辑。
    fn queue_supplement(&self, id: &str, req: BridgeSaveRequest) -> Result<(), String> {
        self.tx.send(BridgeEvent::Supplement { paper_id: id.into(), request: Box::new(req) })
            .map_err(|_| "无法提交收藏补全".into())
    }

    /// 不让文件名参与磁盘路径拼接。
    fn save_pdf(&self, paper_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        if !is_valid_pdf_bytes(bytes) { return Err("PDF 字节无效".into()); }
        let active = |p: &PaperSnapshot| p.id.as_str() == paper_id && p.deleted_at.is_none();
        if !self.cache.read().map_err(|_| "桥接缓存不可用")?.papers.iter().any(active) {
            return Err("目标文献不存在".into());
        }
        let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
        let file_name = if name.is_empty() { "document.pdf".to_owned() } else { name.to_owned() };
        let dir = self.pdf_dir.join(sanitize_item_dir_name(paper_id));
        fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
        let fingerprint = sha256_hex(bytes);
        let target = store_document_bytes(&dir, "pdf", &fingerprint, bytes)?;
        let path = target.to_string_lossy().into_owned();
        let mut guard = self.cache.write().map_err(|_| "桥接缓存不可用")?;
        let paper = guard.papers.iter_mut().find(|p| active(p)).ok_or("目标文献不存在")?;
        apply_pdf_to_paper(paper, &file_name, &path, &fingerprint);
        self.tx.send(BridgeEvent::AttachPdf { paper_id: paper_id.to_owned(), file_name, path, fingerprint })
            .map_err(|_| "无法提交 PDF 附件")?;
        drop(guard);
        self.wake_ui();
        Ok(())
    }
}

/// 同内容重传复用原附件，内容变更时保留原件。
pub(crate) fn apply_pdf_to_paper(
    paper: &mut PaperSnapshot, file_name: &str, path: &str, fingerprint: &str,
) -> Option<AttachmentSnapshot> {
    let now = now_millis();
    let index = paper.attachments.iter().position(|a| reusable_pdf(a, path, fingerprint));
    let att = if let Some(i) = index {
        let old = &mut paper.attachments[i];
        if old.fingerprint.eq_ignore_ascii_case(fingerprint) && std::path::Path::new(&old.path).is_file() {
            return None;
        }
        old.fingerprint = fingerprint.to_owned();
        old.path = path.to_owned();
        old.file_name = file_name.to_owned();
        old.clone()
    } else {
        let prefix = fingerprint.get(..16)?;
        let id = format!("at_bridge_{now}_{prefix}_{}", paper.attachments.len());
        let att = build_attachment_snap(id, "pdf".into(), file_name.into(), path.into(), fingerprint, now);
        paper.attachments.insert(0, att.clone());
        att
    };
    paper.updated_at = now;
    normalize_paper(paper);
    Some(att)
}

/// 仅复用同路径、缺失或实际内容相同的附件。
fn reusable_pdf(att: &AttachmentSnapshot, path: &str, hash: &str) -> bool {
    if att.kind != "pdf" { return false; }
    if att.path == path { return true; }
    if !att.fingerprint.eq_ignore_ascii_case(hash) { return false; }
    let old = std::path::Path::new(&att.path);
    !old.is_file() || litboard_assets::sha256_file(old).is_ok_and(|(actual, _)| actual.eq_ignore_ascii_case(hash))
}

/// 构造未命中查重的默认响应。
fn empty_check_resp() -> BridgeCheckResponse {
    BridgeCheckResponse { ok: true, exists: false, paper_id: None, matched_by: None, pdf_attached: false }
}

/// 已有文档仍可补题录，链接仅用于缺文档时。
pub(crate) fn needs_background(paper: &PaperSnapshot, req: &BridgeSaveRequest) -> bool {
    if !clean_doi(&req.doi).is_empty() && !matches_doi(paper, &req.doi) { return false; }
    let missing = matches_doi(paper, &req.doi) && crate::live_enrich::needs_metadata_enrich(paper);
    let links = !req.pdf_url.is_empty() || !req.oa_url.is_empty() || !req.attachments.is_empty();
    missing || (links && !has_pdf(paper))
}

/// 判断文献是否已挂接 PDF 附件。
fn has_pdf(p: &PaperSnapshot) -> bool {
    !p.pdf_path.is_empty() || p.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty())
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
    let mut paper = litboard_bridge::backend::build_saved_paper(id_str, doi, req)?;
    paper.added_at = now_millis();
    paper.updated_at = paper.added_at;
    normalize_paper(&mut paper);
    Ok(paper)
}
