//! 合并同刊查询，复用七天内有效结果，支持暂停、继续和中断。

use super::{EnrichCredentials, EnrichEvent, EnrichHttpClient, JOURNAL_RANK_SKIP_MS,
    JournalRankConfig, LiveEnrichService, lookup_metadata, now_millis, query_journal_rank_with_cooldown, wake_ui};
use crate::runner::SharedWaker;
use litboard_model::{JournalRankSnapshot, PaperSnapshot};
use litboard_net::{CancelToken, HostThrottle, HostThrottlePolicy, SystemClock};
use std::collections::HashMap;
use std::sync::{Arc, mpsc, atomic::{AtomicBool, Ordering}};
use std::time::Duration;

type Ranks = HashMap<String, Option<(JournalRankSnapshot, i64)>>;

/// 标准化期刊名称，忽略大小写和多余空白。
fn key(paper: &PaperSnapshot) -> String {
    paper.venue.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 同一期刊保留最近一次有效缓存，不延长有效期。
fn valid_ranks(papers: &[PaperSnapshot], now: i64) -> Ranks {
    let mut cached = Ranks::new();
    for p in papers.iter().filter(|p| p.deleted_at.is_none() && !p.venue.trim().is_empty()) {
        let (Some(rank), Some(at)) = (&p.journal_rank, p.journal_rank_checked_at) else { continue };
        if !litboard_integrations::has_journal_rank_data(rank) { continue; }
        if !(0..JOURNAL_RANK_SKIP_MS).contains(&now.saturating_sub(at)) { continue; }
        let current = cached.entry(key(p)).or_default();
        if current.as_ref().is_none_or(|(_, prev)| at > *prev) { *current = Some((rank.clone(), at)); }
    }
    cached
}

/// 每批仅保留自己的取消、暂停、缓存与消息通道。
struct Batch {
    client: Arc<dyn EnrichHttpClient>,
    credentials: EnrichCredentials,
    cancel: CancelToken,
    paused: Arc<AtomicBool>,
    tx: mpsc::Sender<EnrichEvent>,
    waker: SharedWaker,
    throttle: HostThrottle,
    ranks: Ranks,
    ranks_only: bool,
}

impl LiveEnrichService {
    /// 为当前视图或批量补全启动独立任务。
    pub(super) fn launch_batch(&mut self, papers: Vec<PaperSnapshot>, creds: EnrichCredentials, ranks_only: bool, force: bool) -> usize {
        let now = now_millis();
        let ranks = valid_ranks(&papers, now);
        let targets: Vec<_> = papers.into_iter().filter(|p| p.deleted_at.is_none()).filter(|p| {
            if ranks_only {
                let missing_rank = p.journal_rank.as_ref().is_none_or(|r| !litboard_integrations::has_journal_rank_data(r));
                return !p.venue.trim().is_empty() && (missing_rank
                    || p.journal_rank_checked_at.is_none_or(|at| !(0..JOURNAL_RANK_SKIP_MS).contains(&now.saturating_sub(at))));
            }
            force || (super::needs_metadata_enrich(p) && !self.attempted.recent(p, now))
        }).collect();
        let total = targets.len();
        if total == 0 { return 0; }
        self.credentials = creds.clone();
        self.paused = Arc::default();
        let interval = if ranks_only && creds.journal_provider == litboard_integrations::JournalRankProvider::EasyScholar {
            550
        } else { 80 };
        let batch = Batch {
            throttle: HostThrottle::new(HostThrottlePolicy { concurrency: 1, min_interval_ms: interval }),
            client: self.client.clone(), credentials: creds, cancel: CancelToken::new(),
            paused: self.paused.clone(), tx: self.tx.clone(), waker: self.waker.clone(), ranks, ranks_only,
        };
        self.cancel = Some(batch.cancel.clone());
        std::thread::spawn(move || batch.run(targets));
        total
    }

    /// 允许分区查询与元数据补全暂停和恢复。
    pub(crate) fn pause_batch(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    /// 仅查询调用方指定的文献分区。
    pub(crate) fn start_rank_batch(&mut self, papers: Vec<PaperSnapshot>, creds: EnrichCredentials) -> usize {
        self.launch_batch(papers, creds, true, false)
    }
}

impl Batch {
    /// 暂停期间不发下一次请求，中断无需先恢复。
    fn ready(&self) -> bool {
        while self.paused.load(Ordering::Acquire) && !self.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(25));
        }
        !self.cancel.is_cancelled()
    }

    /// 同一批内未命中也不重复查询。
    fn journal(&mut self, paper: &PaperSnapshot, cfg: &JournalRankConfig) -> Option<(JournalRankSnapshot, i64)> {
        if paper.venue.trim().is_empty() || cfg.api_key.trim().is_empty() { return None; }
        let name = key(paper);
        if let Some(cached) = self.ranks.get(&name) {
            let missing = paper.journal_rank.as_ref().is_none_or(|r| !litboard_integrations::has_journal_rank_data(r));
            return cached.clone().filter(|(_, at)| missing || Some(*at) > paper.journal_rank_checked_at);
        }
        if !self.ready() || self.throttle.acquire("journal", &SystemClock, &self.cancel).is_err() { return None; }
        let now = now_millis();
        let mut query = paper.clone();
        query.journal_rank_checked_at = None;
        let rank = query_journal_rank_with_cooldown(self.client.as_ref(), &query, cfg, now)
            .ok().flatten().map(|r| (r, now));
        self.ranks.insert(name, rank.clone());
        rank
    }

    /// 只对缺少的信息发请求，分区独立于题录命中。
    fn run(mut self, papers: Vec<PaperSnapshot>) {
        let (mut done, total, mut updated) = (0, papers.len(), 0);
        let cfg = self.credentials.journal_config();
        for paper in papers {
            if !self.ranks_only && self.throttle.acquire("metadata", &SystemClock, &self.cancel).is_err() { break; }
            if !self.ready() { break; }
            let meta = (!self.ranks_only).then(|| self.metadata(&paper)).flatten();
            if self.cancel.is_cancelled() { break; }
            let rank = self.journal(&paper, &cfg);
            if self.cancel.is_cancelled() { break; }
            done += 1;
            updated += usize::from(meta.is_some() || rank.is_some());
            let event = EnrichEvent::PaperPatched {
                paper_id: paper.id.as_str().to_owned(), baseline: litboard_core::entity_sha1_hash(&paper),
                meta: Box::new(meta.unwrap_or_default()), journal_rank: rank.map(|(r, t)| (Box::new(r), t)),
                done, total, updated,
            };
            if self.tx.send(event).is_err() { return; }
            wake_ui(&self.waker);
        }
        let _ = self.tx.send(EnrichEvent::BatchFinished { done, total, updated, cancelled: self.cancel.is_cancelled() || done < total });
        wake_ui(&self.waker);
    }

    /// 按 DOI 查询，未命中时以可信题名补查。
    fn metadata(&self, paper: &PaperSnapshot) -> Option<super::EnrichedMetadata> {
        let http = CancelHttp { batch: self };
        if !paper.doi.trim().is_empty() && let Ok(meta) = crate::live_enrich_http::lookup_by_doi_for_paper(&http, paper, &self.credentials) { return Some(meta); }
        if !paper.isbn.trim().is_empty() && let Ok(meta) = lookup_metadata(&http, &format!("ISBN:{}",paper.isbn), &self.credentials) { return Some(meta); }
        crate::live_enrich_http::lookup_by_title_matching(&http,&paper.title,&self.credentials,|m| {
            paper.doi.is_empty() || m.doi.is_empty() || litboard_model::normalize_doi(&paper.doi)
                .eq_ignore_ascii_case(&litboard_model::normalize_doi(&m.doi))
        }).ok()
    }
}

/// 请求间检查取消，也拒绝取消期间返回的结果。
struct CancelHttp<'a> { batch: &'a Batch }

impl EnrichHttpClient for CancelHttp<'_> {
    /// 取消后不再发起回退查询。
    fn get_text(&self, url: &str, headers: &[(&str,&str)]) -> Result<(u16,String),String> {
        self.batch.cancel.check().map_err(|e| e.to_string())?;
        let response = self.batch.client.get_text(url,headers);
        self.batch.cancel.check().map_err(|e| e.to_string())?;
        response
    }

    /// 仅允许元数据 GET 请求。
    fn post_text(&self, _: &str, _: &[(&str,&str)], _: &[u8]) -> Result<(u16,String),String> {
        Err("题录查询不允许上传".into())
    }
}

impl Drop for LiveEnrichService {
    /// 退出时唤醒并停止已暂停的批次。
    fn drop(&mut self) {
        self.cancel_batch();
    }
}
