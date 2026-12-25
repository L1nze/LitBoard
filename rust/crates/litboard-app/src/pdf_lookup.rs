//! 仅正式桌面启用 PDF 自动补全。先保存本地条目，再异步查询，按附件身份核对回填。

#[path = "pdf_lookup_http.rs"]
mod http;
#[cfg(test)]
#[path = "pdf_lookup_tests.rs"]
mod tests;

use super::{EnrichHttpClient, EnrichedMetadata, merge_enriched_into_paper, wake_ui};
use crate::actions_library::now_millis;
use crate::runner::SharedWaker;
use crate::state::AppState;
use http::{BUDGET, Query, TimedHttp};
use litboard_model::{PaperSnapshot, normalize_doi, normalize_paper};
use litboard_types::PaperId;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// 扩展收藏仅按有效 DOI 进行匿名检索。
pub(super) fn lookup_bookmark_doi(doi: &str, http: &dyn EnrichHttpClient) -> Option<EnrichedMetadata> {
    let end = Instant::now() + BUDGET;
    Query::new(doi, "", "").lookup(&TimedHttp { end, transport: Some(http) }, end).map(|(m, _)| m)
}

struct Job {
    id: PaperId,
    fingerprint: String,
    baseline: String,
    query: Query,
}

type Completion = (Job, Option<(EnrichedMetadata, bool)>);

/// 同时最多处理三个文档，每个文档独立计时。
pub(super) struct PdfLookups {
    queue: VecDeque<Job>,
    pending_ids: HashSet<String>,
    unscheduled: Vec<String>,
    active: usize,
    tx: mpsc::Sender<Completion>,
    rx: mpsc::Receiver<Completion>,
    transport: Option<Arc<dyn EnrichHttpClient>>,
    budget: Duration,
    waker: SharedWaker,
}

impl PdfLookups {
    /// 创建空队列，未导入 PDF 时不启动线程。
    fn new(waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            queue: VecDeque::new(), pending_ids: HashSet::new(), unscheduled: Vec::new(), active: 0, tx, rx,
            transport: None, budget: BUDGET, waker,
        }
    }

    /// 仅将筛选过的检索字段交给网络客户端。
    fn start_pending(&mut self) {
        while self.active < 3 {
            let Some(job) = self.queue.pop_front() else { break };
            let (tx, waker) = (self.tx.clone(), self.waker.clone());
            let (transport, budget) = (self.transport.clone(), self.budget);
            let id = job.id.as_str().to_owned();
            let worker = std::thread::Builder::new().name("pdf-metadata".into()).spawn(move || {
                let end = Instant::now() + budget;
                let http = TimedHttp { end, transport: transport.as_deref() };
                let result = job.query.lookup(&http, end);
                if tx.send((job, result)).is_ok() { wake_ui(&waker); }
            });
            if worker.is_ok() { self.active += 1; } else { self.pending_ids.remove(&id); self.unscheduled.push(id); }
        }
    }

    /// 取回已完成的请求并补上空闲名额。
    fn drain(&mut self) -> Vec<Completion> {
        let completed: Vec<_> = self.rx.try_iter().collect();
        for (job, _) in &completed { self.pending_ids.remove(job.id.as_str()); }
        self.active = self.active.saturating_sub(completed.len());
        self.start_pending();
        completed
    }
}

impl AppState {
    /// 为正式桌面会话启用匿名元数据检索。
    pub fn enable_pdf_import_enrichment(&mut self) {
        let service = &mut self.integrations.enrich;
        service.pdf = Some(PdfLookups::new(service.waker.clone()));
    }

    /// 恢复或切换文献库时隔离上个库的任务。
    pub(crate) fn reset_pdf_lookups(&mut self) {
        let service = &mut self.integrations.enrich;
        service.cancel_batch();
        if let Some(cancel) = service.oa_cancel.take() { cancel.cancel(); }
        service.reset_checkpoint();
        service.clear_auto_rank_state();
        service.bookmarks = None;
        (service.tx, service.rx) = mpsc::channel();
        let view = &mut self.view.integrations.enrich;
        view.running = false;
        view.paused = false;
        view.add_lookup_busy = false;
        view.pdf_fetching_id = None;
        self.integrations.pending_pdf_export.clear();
        if let Some(pool) = &mut service.pdf {
            let mut empty = PdfLookups::new(pool.waker.clone());
            empty.transport = pool.transport.clone();
            empty.budget = pool.budget;
            *pool = empty;
        }
    }

    /// 只为已保存的新 PDF 建立异步查询。
    #[cfg(test)]
    pub(crate) fn enqueue_pdf_lookup(&mut self, id: &PaperId, fingerprint: &str, doi: &str, title: Option<&str>, issn: &str) {
        self.enqueue_pdf_lookup_with_arxiv(id, fingerprint, doi, "", title, issn);
    }

    /// 携带 DOI、arXiv、可信题名和 ISSN 建立 PDF 异步题录查询。
    pub(crate) fn enqueue_pdf_lookup_with_arxiv(
        &mut self, id: &PaperId, fingerprint: &str, doi: &str, arxiv: &str, title: Option<&str>, issn: &str,
    ) {
        if self.integrations.enrich.pdf.is_none() { return; }
        let query = Query::new_with_arxiv(doi, arxiv, title.unwrap_or_default(), issn);
        if query.doi.is_empty() && query.arxiv.is_empty() && query.title.is_empty() && query.issn.is_empty() { return; }
        let Some(entry) = self.workspace_ref().papers.iter().find(|p| &p.id == id) else { return };
        let baseline = litboard_core::entity_sha1_hash(entry);
        let Some(pool) = &mut self.integrations.enrich.pdf else { return };
        pool.pending_ids.insert(id.as_str().to_owned());
        pool.queue.push_back(Job { id: id.clone(), fingerprint: fingerprint.to_owned(), baseline, query });
        pool.start_pending();
    }

    /// 对齐旧版，在导入或补齐期刊名后静默补查导入项与当前视图缺失的期刊分区。
    pub(crate) fn maybe_auto_refresh_visible_ranks(&mut self) {
        if self.library.is_none() { return; }
        let creds = self.integrations.enrich.credentials().clone();
        if creds.journal_api_key.trim().is_empty() {
            self.integrations.enrich.pending_auto_rank_refresh = false;
            let _ = self.integrations.enrich.take_pending_rank_papers();
            return;
        }
        if self.view.integrations.enrich.running || self.settings_rt.bg.sync_revision.is_some()
            || self.view.sync_dialogs.remote_plan_open
        {
            self.integrations.enrich.pending_auto_rank_refresh = true;
            return;
        }
        self.integrations.enrich.pending_auto_rank_refresh = false;
        let selected = self.collect_auto_rank_targets();
        let total = self.integrations.enrich.start_rank_batch(selected, creds);
        if total == 0 { return; }
        let e = &mut self.view.integrations.enrich;
        (e.ranks_only, e.running, e.paused, e.done, e.total, e.updated) = (true, true, false, 0, total, 0);
        e.status_text = format!("正在自动补查期刊分区，共 {total} 篇文献");
    }

    /// 汇总待查文献并按期刊名去重，防止无分区期刊反复触发。
    fn collect_auto_rank_targets(&mut self) -> Vec<PaperSnapshot> {
        let mut ids: HashSet<PaperId> = self.view.visible_papers.iter().map(|p| p.id.clone()).collect();
        ids.extend(self.integrations.enrich.take_pending_rank_papers());
        let candidates: Vec<_> = self.workspace_ref().papers.iter()
            .filter(|p| p.deleted_at.is_none() && ids.contains(&p.id)
                && !p.venue.trim().is_empty() && !p.venue.eq_ignore_ascii_case("arxiv")
                && p.journal_rank.as_ref().is_none_or(|r| !litboard_integrations::has_journal_rank_data(r)))
            .cloned().collect();
        let (mut selected, mut batch_venues) = (Vec::new(), HashSet::new());
        for paper in candidates {
            let key = paper.venue.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
            if batch_venues.contains(&key) || self.integrations.enrich.mark_auto_rank_venue(key.clone()) {
                batch_venues.insert(key);
                selected.push(paper);
            }
        }
        selected
    }

    /// 自动归并完成前，避免登记随即被移除的临时条目。
    pub(crate) fn pending_pdf_lookup_ids(&self) -> HashSet<String> {
        self.integrations.enrich.pdf.as_ref().map(|p| p.pending_ids.clone()).unwrap_or_default()
    }

    /// 忽略未命中结果，只提示真实写入错误。
    pub(crate) fn poll_pdf_lookups(&mut self, notices: &mut Vec<String>) {
        let Some(pool) = &mut self.integrations.enrich.pdf else { return };
        let completed = pool.drain();
        for id in pool.unscheduled.drain(..) {
            if let Some(svc) = &mut self.library { svc.schedule_registration(&id); }
        }
        for (job, result) in completed {
            if let Some(svc) = &mut self.library { svc.schedule_registration(job.id.as_str()); }
            if let Some((meta, exact)) = result && let Err(error) = self.apply_pdf_lookup(job, meta, exact) {
                notices.push(error);
            }
        }
    }

    /// 仅精确 DOI 或 arXiv 可纠正刚建条的本地识别结果。
    fn apply_pdf_lookup(&mut self, job: Job, mut meta: EnrichedMetadata, exact: bool) -> Result<(), String> {
        let Some(entry) = self.eligible_lookup_entry(&job) else { return Ok(()) };
        meta.doi = normalize_doi(&meta.doi);
        if !meta.doi.is_empty() && entry.doi.is_empty() {
            let mut hits = self.workspace_ref().papers.iter().filter(|p| p.id != job.id && p.deleted_at.is_none()
                && normalize_doi(&p.doi).eq_ignore_ascii_case(&meta.doi));
            if let Some(target) = hits.next().cloned() {
                if hits.next().is_some() { return Ok(()); }
                return self.merge_lookup_hit(entry, target, &meta);
            }
        }
        let mut paper = entry.clone();
        if exact && self.library.as_ref().is_some_and(|lib| lib.is_fresh_pdf_source(&entry)) {
            correct_pdf_metadata(&mut paper, &meta);
        }
        merge_enriched_into_paper(&mut paper, &meta);
        if paper != entry {
            let need_rank = !paper.venue.trim().is_empty()
                && paper.journal_rank.as_ref().is_none_or(|r| !litboard_integrations::has_journal_rank_data(r));
            let paper_id = paper.id.clone();
            paper.updated_at = now_millis();
            normalize_paper(&mut paper);
            self.persist_paper(paper)?;
            if need_rank && !self.integrations.enrich.credentials().journal_api_key.trim().is_empty() {
                self.integrations.enrich.queue_auto_rank_paper(paper_id);
                self.maybe_auto_refresh_visible_ranks();
            }
        }
        Ok(())
    }

    /// 核对条目未被用户编辑且仍持有原 PDF 指纹。
    fn eligible_lookup_entry(&self, job: &Job) -> Option<PaperSnapshot> {
        if self.view.detail_editing || self.view.restore_json_prompt.is_some() || self.has_unsaved_library_changes() {
            return None;
        }
        let entry = self.workspace_ref().papers.iter().find(|p| p.id == job.id && p.deleted_at.is_none())?;
        let same_att = entry.attachments.iter().any(|a| a.kind == "pdf" && a.fingerprint == job.fingerprint);
        (same_att && litboard_core::entity_sha1_hash(entry) == job.baseline).then(|| entry.clone())
    }

    /// 仅归并未编辑的新条目，保留旧题录身份。
    fn merge_lookup_hit(&mut self, imported: PaperSnapshot, mut target: PaperSnapshot, meta: &EnrichedMetadata) -> Result<(), String> {
        let Some(library) = self.library.as_mut() else { return Ok(()) };
        if !self.view.new_note_content.is_empty()
            || self.view.reader_tabs.iter().any(|tab| tab.paper_id == imported.id)
        {
            return Ok(());
        }
        let selected = self.view.selected_paper().is_some_and(|p| p.id == imported.id);
        let keep = target.id.clone();
        litboard_core::merge_import_into_base(&mut target, &imported);
        merge_enriched_into_paper(&mut target, meta);
        target.updated_at = now_millis();
        normalize_paper(&mut target);
        library.merge_fresh_pdf(&imported, target)
            .map_err(|e| format!("未自动合并，已保留两条文献：{e}"))?;
        let (undo, redo) = library.history_flags();
        self.sync_undo_flags(undo, redo);
        self.view.gov.checked_ids.remove(&imported.id);
        self.view.expanded_paper_ids.remove(&imported.id);
        self.rebuild_projection();
        if selected { self.handle_select_paper(Some(keep)); }
        self.view.status_banner = Some("已按 DOI 将新导入的 PDF 归入已有文献".into());
        Ok(())
    }
}

/// 可信 DOI 优先于同次导入的本地版面猜测。
fn correct_pdf_metadata(paper: &mut PaperSnapshot, meta: &EnrichedMetadata) {
    if !meta.title.trim().is_empty() { paper.title.clone_from(&meta.title); }
    if !meta.authors.is_empty() {
        paper.creators.clear();
        paper.authors.clone_from(&meta.authors);
    }
    if meta.year.is_some() && meta.year != paper.year {
        paper.year = meta.year;
        paper.date.clear();
    }
    for (field, value) in [(&mut paper.volume, &meta.volume), (&mut paper.issue, &meta.issue),
        (&mut paper.pages, &meta.pages), (&mut paper.venue, &meta.venue), (&mut paper.abstract_text, &meta.abstract_text)] {
        if !value.trim().is_empty() { field.clone_from(value); }
    }
}
