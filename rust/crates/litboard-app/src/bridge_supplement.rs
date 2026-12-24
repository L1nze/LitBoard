//! 浏览器收藏落库后串行处理 DOI 补全、页面 PDF、开放获取回退和最多五个附加文档。

use super::{EnrichEvent, EnrichHttpClient, EnrichedMetadata, LiveEnrichService, merge_enriched_into_paper, needs_metadata_enrich, wake_ui};
use crate::live_bridge_backend::needs_background;
use crate::live_oa_pdf::{DownloadedPdf, download};
use litboard_research::acquisition::PdfAccess;
use crate::live_update::guarded_http;
use crate::state::AppState;
use litboard_bridge::{BridgeSaveRequest, backend::{folder_is_active, matches_doi, merge_bookmark}, clean_doi};
use litboard_model::{PaperSnapshot, normalize_paper, parse_creator_name};
use litboard_net::UrlPolicy;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

pub(super) struct Job {
    paper: PaperSnapshot,
    request: Box<BridgeSaveRequest>,
    directory: PathBuf,
    access: PdfAccess,
    http: Arc<dyn EnrichHttpClient>,
}

impl AppState {
    /// 先提交本地补缺，再按联网设置调度。
    pub(crate) fn supplement_bookmark(&mut self, id: &str, request: Box<BridgeSaveRequest>) -> Result<(), String> {
        let Some(paper) = self.save_bookmark_patch(id, &request)? else { return Ok(()); };
        let service = &self.integrations.enrich;
        if service.pdf.is_none() || self.has_unsaved_library_changes() || !needs_background(&paper, &request) {
            return Ok(());
        }
        let Some(dir) = self.integrations.library_dir.as_ref() else { return Ok(()); };
        let job = Job {
            paper, request, directory: dir.join("bridge_pdfs"),
            access: PdfAccess { allow_loopback:service.oa_url_policy == UrlPolicy::HttpsOrLocalhost, ..Default::default() },
            http: service.client.clone(),
        };
        self.integrations.enrich.bookmark_queue().try_send(job).map_err(|_| "后台队列已满，已保留本地题录".into())
    }

    /// 对最新活跃题录重验 DOI 和归属目录。
    fn save_bookmark_patch(&mut self, id: &str, req: &BridgeSaveRequest) -> Result<Option<PaperSnapshot>, String> {
        let ws = self.workspace_ref();
        let Some(current) = ws.papers.iter().find(|p| p.id.as_str() == id && p.deleted_at.is_none()) else {
            return Ok(None);
        };
        if !clean_doi(&req.doi).is_empty() && !matches_doi(current, &req.doi) { return Ok(None); }
        let mut paper = current.clone();
        let mut changed = merge_bookmark(&mut paper, req);
        if folder_is_active(&ws.folders, &req.folder_id) { changed |= req.merge_folder(&mut paper); }
        if changed {
            if current.authors.is_empty() && !paper.creators.is_empty() {
                paper.creators.extend(paper.authors.iter().filter_map(|a| parse_creator_name(a)));
            }
            paper.updated_at = crate::actions_library::now_millis();
            normalize_paper(&mut paper);
            self.persist_paper(paper.clone())?;
        }
        Ok(Some(paper))
    }
}

impl LiveEnrichService {
    /// 按需创建单个工作线程，限制积压数量。
    fn bookmark_queue(&mut self) -> &mpsc::SyncSender<Job> {
        self.bookmarks.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel::<Job>(32);
            let (events, waker) = (self.tx.clone(), self.waker.clone());
            std::thread::spawn(move || {
                while let Ok(job) = rx.recv() {
                    let meta = job.lookup();
                    let files = job.download();
                    let event = EnrichEvent::Bookmark { baseline: Box::new(job.paper), meta: meta.map(Box::new), files };
                    if events.send(event).is_err() { break; }
                    wake_ui(&waker);
                }
            });
            tx
        })
    }
}

/// 提交前排除请求期间修改或清空的题录字段。
pub(crate) fn merge_bookmark_result(paper: &mut PaperSnapshot, baseline: &PaperSnapshot, meta: &mut EnrichedMetadata) -> bool {
    discard_stale_fields(paper, baseline, meta);
    let replace_title = paper.title == paper.doi && !meta.title.trim().is_empty();
    if replace_title { paper.title.clone_from(&meta.title); }
    merge_enriched_into_paper(paper, meta) || replace_title
}

/// 按每个字段及摘要来源保留并发编辑。
fn discard_stale_fields(paper: &PaperSnapshot, baseline: &PaperSnapshot, meta: &mut EnrichedMetadata) {
    if paper.authors != baseline.authors || paper.creators != baseline.creators { meta.authors.clear(); }
    if paper.year != baseline.year || paper.date != baseline.date { meta.year = None; }
    if paper.citations != baseline.citations || paper.citation_source != baseline.citation_source { meta.citations = None; }
    if paper.source_meta.get("abstractPreview") != baseline.source_meta.get("abstractPreview") {
        meta.abstract_text.clear();
    }
    for (field, current, before) in [
        (&mut meta.title, &paper.title, &baseline.title), (&mut meta.venue, &paper.venue, &baseline.venue),
        (&mut meta.abstract_text, &paper.abstract_text, &baseline.abstract_text),
        (&mut meta.url, &paper.url, &baseline.url), (&mut meta.oa_url, &paper.oa_url, &baseline.oa_url),
        (&mut meta.volume, &paper.volume, &baseline.volume), (&mut meta.issue, &paper.issue, &baseline.issue),
        (&mut meta.pages, &paper.pages, &baseline.pages), (&mut meta.issn, &paper.issn, &baseline.issn),
        (&mut meta.publisher, &paper.publisher, &baseline.publisher), (&mut meta.isbn, &paper.isbn, &baseline.isbn),
        (&mut meta.openalex_id, &paper.openalex_id, &baseline.openalex_id),
    ] {
        if current != before { field.clear(); }
    }
}

impl Job {
    /// 仅用明确 DOI 补缺，不携带用户凭据。
    fn lookup(&self) -> Option<super::EnrichedMetadata> {
        if self.request.doi.is_empty() || !needs_metadata_enrich(&self.paper) { return None; }
        super::pdf_lookup::lookup_bookmark_doi(&self.paper.doi, self.http.as_ref())
    }

    /// 浏览器登录态留给扩展，公开链接由桌面后台解析。
    fn fetch(&self, url: &str, resolve: bool) -> Option<DownloadedPdf> {
        let mut paper = self.paper.clone();
        if !resolve {
            let host = guarded_http::target(url, self.access.allow_loopback).ok()?.host.to_lowercase();
            if host == "cnki.net" || host.ends_with(".cnki.net") { return None; }
            paper.oa_url = url.into();
            paper.doi.clear();
            paper.url.clear();
            paper.openalex_id.clear();
            paper.research_ids.clear();
        } else {
            paper.oa_url.clear();
            paper.url.clear();
        }
        let mock = self.access.allow_loopback.then(||self.http.clone());
        download(&paper,&self.directory,&self.access,mock,&litboard_net::CancelToken::new(),false).ok()
    }

    /// 主文优先尝试页面提供的链接，再按可靠标识补充来源。
    fn download(&self) -> Vec<DownloadedPdf> {
        let mut files = Vec::new();
        if self.paper.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty()) { return files; }
        let mut seen = HashSet::new();
        let mut fetch = |url: &str| {
            if url.is_empty() || url.len() > 2000 || !seen.insert(url.to_owned()) { return None; }
            self.fetch(url,false)
        };
        let req = &self.request;
        let primary = fetch(&req.pdf_url).or_else(|| fetch(&req.oa_url)).or_else(|| {
            if req.doi.is_empty() || self.paper.doi.is_empty() { return None; }
            self.fetch("", true)
        });
        for extra in req.attachments.iter().take(5) {
            if let Some(mut file) = fetch(&extra.url) {
                if let Some(name) = extra.file_name.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()) {
                    file.file_name = name.chars().take(200).collect();
                }
                files.push(file);
            }
        }
        files.extend(primary);
        files
    }
}
