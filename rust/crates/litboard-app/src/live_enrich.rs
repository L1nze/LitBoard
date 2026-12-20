//! 可中断后台批量元数据补全协调器：支持断点续跑、增量落盘、主机节流与 SharedWaker 实时进度推送。

use crate::actions_library::now_millis;
pub use crate::live_enrich_http::{
    EnrichHttpClient, EnrichedMetadata, JOURNAL_RANK_SKIP_MS, JournalRankConfig, UreqHttpClient,
    lookup_metadata, query_journal_rank_with_cooldown,
};
use crate::runner::SharedWaker;
use litboard_model::{JournalRankSnapshot, PaperSnapshot};
use litboard_net::{CancelToken, HostThrottle, HostThrottlePolicy, SystemClock};
use std::collections::HashSet;
use std::sync::{Arc, mpsc};
use std::thread;

/// 后台元数据检索与批量补全发往主线程的事件。
#[derive(Debug, Clone)]
pub enum EnrichEvent {
    /// 「添加文献」单篇在线检索完成。
    SingleLookup(Result<EnrichedMetadata, String>),
    /// 批量补全命中单篇元数据（增量立即持久化）。
    PaperPatched {
        #[doc = "文献 ID。"] paper_id: String,
        #[doc = "命中的元数据补丁。"] meta: Box<EnrichedMetadata>,
        #[doc = "可选更新的期刊分区。"] journal_rank: Option<Box<JournalRankSnapshot>>,
        #[doc = "当前已完成篇数。"] done: usize,
        #[doc = "本批总待补篇数。"] total: usize,
        #[doc = "本批已更新篇数。"] updated: usize,
    },
    /// 单篇已处理但无新增字段（用于推进进度条）。
    Progress {
        #[doc = "已处理篇数。"] done: usize,
        #[doc = "总待补篇数。"] total: usize,
        #[doc = "已更新篇数。"] updated: usize,
    },
    /// 批量补全结束或被用户中断。
    BatchFinished {
        #[doc = "已处理篇数。"] done: usize,
        #[doc = "总待补篇数。"] total: usize,
        #[doc = "已命中更新篇数。"] updated: usize,
        #[doc = "是否由用户点击「中断补全」停止。"] cancelled: bool,
    },
}

/// 后台可中断元数据补全协调器。
pub struct LiveEnrichService {
    client: Arc<dyn EnrichHttpClient>,
    cancel: Option<CancelToken>,
    attempted_ids: HashSet<String>,
    tx: mpsc::Sender<EnrichEvent>,
    rx: mpsc::Receiver<EnrichEvent>,
    waker: SharedWaker,
}

impl LiveEnrichService {
    /// 使用默认 `UreqHttpClient` 创建补全服务。
    pub fn new(waker: SharedWaker) -> Self {
        Self::with_client(Arc::new(UreqHttpClient::default()), waker)
    }

    /// 使用自定义 HTTP 客户端创建补全服务（便于离线集成测试）。
    pub fn with_client(client: Arc<dyn EnrichHttpClient>, waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { client, cancel: None, attempted_ids: HashSet::new(), tx, rx, waker }
    }

    /// 替换底层 HTTP 客户端（供测试注入离线模拟 API）。
    pub fn set_client(&mut self, client: Arc<dyn EnrichHttpClient>) {
        self.client = client;
    }

    /// 异步启动「添加文献」单篇 DOI / arXiv / 标题在线检索。
    pub fn start_single_lookup(&self, query: String) {
        let client = Arc::clone(&self.client);
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            let res = lookup_metadata(client.as_ref(), &query);
            let _ = tx.send(EnrichEvent::SingleLookup(res));
            wake_ui(&waker);
        });
    }

    /// 启动可中断后台批量补全（仅处理缺摘要/DOI/期刊/年份的文献，支持断点续跑）。
    pub fn start_batch(&mut self, papers: Vec<PaperSnapshot>, jcfg: JournalRankConfig) -> usize {
        let targets: Vec<PaperSnapshot> = papers
            .into_iter()
            .filter(|p| p.deleted_at.is_none() && needs_metadata_enrich(p))
            .filter(|p| !self.attempted_ids.contains(p.id.as_str()))
            .collect();
        if targets.is_empty() {
            self.attempted_ids.clear();
            return 0;
        }
        let total = targets.len();
        let token = CancelToken::new();
        self.cancel = Some(token.clone());
        let client = Arc::clone(&self.client);
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            run_batch_loop(client.as_ref(), &targets, &jcfg, &token, &tx, &waker);
        });
        total
    }

    /// 中断正在进行的批量补全（已命中结果会保留在库中，下次从断点继续）。
    pub fn cancel_batch(&mut self) {
        if let Some(tok) = &self.cancel {
            tok.cancel();
        }
    }

    /// 标记指定文献已在本断点周期处理过。
    pub fn mark_attempted(&mut self, paper_id: &str) {
        self.attempted_ids.insert(paper_id.to_owned());
    }

    /// 清空断点记录（整批完成后调用）。
    pub fn reset_checkpoint(&mut self) {
        self.attempted_ids.clear();
        self.cancel = None;
    }

    /// 查询单篇文献期刊分区（7 天内已查项自动跳过）。
    pub fn query_journal_rank_now(
        &self,
        paper: &PaperSnapshot,
        jcfg: &JournalRankConfig,
    ) -> Result<Option<JournalRankSnapshot>, String> {
        query_journal_rank_with_cooldown(self.client.as_ref(), paper, jcfg, now_millis())
    }

    /// 非阻塞拉取后台补全事件。
    pub fn drain_events(&mut self) -> Vec<EnrichEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

/// 判断文献是否缺失关键元数据字段（摘要、DOI、期刊或年份）。
pub fn needs_metadata_enrich(p: &PaperSnapshot) -> bool {
    p.abstract_text.trim().is_empty()
        || p.doi.trim().is_empty()
        || p.venue.trim().is_empty()
        || p.year.is_none()
}

/// 将 `EnrichedMetadata` 增量合并到 `PaperSnapshot`（仅补空字段，不破坏已有内容）。
pub fn merge_enriched_into_paper(paper: &mut PaperSnapshot, meta: &EnrichedMetadata) -> bool {
    let mut changed = false;
    if paper.title.trim().is_empty() && !meta.title.is_empty() { paper.title = meta.title.clone(); changed = true; }
    if paper.authors.is_empty() && !meta.authors.is_empty() { paper.authors = meta.authors.clone(); changed = true; }
    if paper.year.is_none() && meta.year.is_some() { paper.year = meta.year; changed = true; }
    if paper.venue.trim().is_empty() && !meta.venue.is_empty() { paper.venue = meta.venue.clone(); changed = true; }
    if paper.doi.trim().is_empty() && !meta.doi.is_empty() { paper.doi = meta.doi.clone(); changed = true; }
    if paper.abstract_text.trim().is_empty() && !meta.abstract_text.is_empty() {
        paper.abstract_text = meta.abstract_text.clone(); changed = true;
    }
    if paper.url.trim().is_empty() && !meta.url.is_empty() { paper.url = meta.url.clone(); changed = true; }
    if paper.citations.is_none() && meta.citations.is_some() { paper.citations = meta.citations; changed = true; }
    changed
}

/// 批量后台循环：按序查元数据与可选期刊分区，每篇命中即刻推送增量更新并检查取消令牌。
fn run_batch_loop(
    client: &dyn EnrichHttpClient,
    targets: &[PaperSnapshot],
    jcfg: &JournalRankConfig,
    cancel: &CancelToken,
    tx: &mpsc::Sender<EnrichEvent>,
    waker: &SharedWaker,
) {
    let total = targets.len();
    let throttle = HostThrottle::new(HostThrottlePolicy { concurrency: 2, min_interval_ms: 80 });
    let clock = SystemClock;
    let (mut done, mut updated) = (0usize, 0usize);
    for paper in targets {
        if cancel.is_cancelled() || throttle.acquire("api.crossref.org", &clock, cancel).is_err() {
            let _ = tx.send(EnrichEvent::BatchFinished { done, total, updated, cancelled: true });
            wake_ui(waker);
            return;
        }
        let query = if !paper.doi.trim().is_empty() { paper.doi.as_str() } else { paper.title.as_str() };
        let meta = lookup_metadata(client, query).ok();
        let rank = query_journal_rank_with_cooldown(client, paper, jcfg, now_millis()).ok().flatten();
        done += 1;
        if let Some(m) = meta {
            updated += 1;
            let _ = tx.send(EnrichEvent::PaperPatched {
                paper_id: paper.id.as_str().to_owned(),
                meta: Box::new(m),
                journal_rank: rank.map(Box::new),
                done, total, updated,
            });
        } else {
            let _ = tx.send(EnrichEvent::Progress { done, total, updated });
        }
        wake_ui(waker);
    }
    let _ = tx.send(EnrichEvent::BatchFinished { done, total, updated, cancelled: false });
    wake_ui(waker);
}

/// 唤醒主 UI 事件循环立即消费后台补全事件。
fn wake_ui(waker: &SharedWaker) {
    if let Ok(guard) = waker.lock() && let Some(w) = guard.as_ref() {
        w.wake();
    }
}
