//! 可中断后台批量元数据补全与 OA PDF 下载协调器：支持凭据配置、断点续跑、增量落盘与 SharedWaker 唤醒。

#[path = "pdf_lookup.rs"]
mod pdf_lookup;
#[path = "enrich_batch.rs"]
mod batch;
#[path = "bridge_supplement.rs"]
mod bookmark;
pub(crate) use bookmark::merge_bookmark_result;
#[path = "enrich_ledger.rs"]
mod ledger;
#[path = "enrich_merge.rs"]
mod merge;
pub use merge::{needs_metadata_enrich, merge_enriched_into_paper};

use crate::actions_library::now_millis;
pub use crate::live_enrich_http::{
    EnrichCredentials, EnrichHttpClient, EnrichedMetadata, JOURNAL_RANK_SKIP_MS, JournalRankConfig,
    UreqHttpClient, lookup_metadata, query_journal_rank_with_cooldown,
};
use crate::live_oa_pdf::{DownloadedPdf, download};
use litboard_research::acquisition::PdfAccess;
use crate::runner::SharedWaker;
use litboard_model::{JournalRankSnapshot, PaperSnapshot};
use litboard_net::{CancelToken, UrlPolicy};
use litboard_types::PaperId;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

/// 后台元数据检索、批量补全与 OA PDF 下载发往主线程的事件。
#[derive(Debug, Clone)]
pub enum EnrichEvent {
    /// 「添加文献」单篇在线检索完成。
    SingleLookup {
        /// 发起检索的输入。
        query: String,
        /// 题录结果或检索错误。
        result: Result<Box<EnrichedMetadata>, String>,
    },
    /// 批量补全命中单篇元数据（增量立即持久化）。
    PaperPatched {
        #[doc = "文献 ID。"] paper_id: String,
        #[doc = "查询时的本地文献签名。"] baseline: String,
        #[doc = "命中的元数据补丁。"] meta: Box<EnrichedMetadata>,
        #[doc = "可选更新的期刊分区。"] journal_rank: Option<(Box<JournalRankSnapshot>, i64)>,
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
    /// 扩展收藏后台任务完成。
    Bookmark {
        #[doc = "请求发出时的文献快照。"] baseline: Box<PaperSnapshot>,
        #[doc = "补充题录。"] meta: Option<Box<EnrichedMetadata>>,
        #[doc = "新下载文件。"] files: Vec<DownloadedPdf>,
    },
    /// 单篇开放获取 PDF 后台下载结果。
    OaPdfFetched {
        #[doc = "目标文献 ID。"] paper_id: String,
        #[doc = "成功时返回落盘元数据，失败时返回可读原因。"] result: Result<DownloadedPdf, String>,
    },
}

/// 后台可中断元数据补全与 OA PDF 下载协调器。
pub struct LiveEnrichService {
    pdf: Option<pdf_lookup::PdfLookups>,
    bookmarks: Option<mpsc::SyncSender<bookmark::Job>>,
    client: Arc<dyn EnrichHttpClient>,
    credentials: EnrichCredentials,
    oa_url_policy: UrlPolicy,
    pub(crate) oa_cancel: Option<CancelToken>,
    cancel: Option<CancelToken>,
    paused: Arc<std::sync::atomic::AtomicBool>,
    attempted: ledger::Ledger,
    pub(crate) add_lookup_baseline: Option<(litboard_ui::AddPaperDraft, String, bool, String)>,
    tx: mpsc::Sender<EnrichEvent>,
    rx: mpsc::Receiver<EnrichEvent>,
    waker: SharedWaker,
    pub(crate) pending_auto_rank_refresh: bool,
    pending_rank_papers: HashSet<PaperId>,
    auto_rank_attempted_venues: HashSet<String>,
    deferred_events: VecDeque<EnrichEvent>,
}

impl LiveEnrichService {
    /// 使用默认 `UreqHttpClient` 与公网 HTTPS 防 SSRF 策略创建补全服务。
    pub fn new(waker: SharedWaker) -> Self {
        Self::with_client(Arc::new(UreqHttpClient::default()), waker)
    }

    /// 使用自定义 HTTP 客户端创建补全服务（便于离线集成测试）。
    pub fn with_client(client: Arc<dyn EnrichHttpClient>, waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pdf: None, bookmarks: None, client, credentials: EnrichCredentials::default(),
            oa_url_policy: UrlPolicy::PublicHttpsOnly, oa_cancel: None,
            cancel: None, paused: Arc::default(), attempted: ledger::Ledger::default(),
            add_lookup_baseline: None, tx, rx, waker,
            pending_auto_rank_refresh: false,
            pending_rank_papers: HashSet::new(),
            auto_rank_attempted_venues: HashSet::new(),
            deferred_events: VecDeque::new(),
        }
    }

    /// 替换底层 HTTP 客户端（供测试注入离线模拟 API）。
    pub fn set_client(&mut self, client: Arc<dyn EnrichHttpClient>) { self.client = client; }

    /// 更新检索与分区凭据，变更密钥时触发补查。
    pub fn set_credentials(&mut self, creds: EnrichCredentials) {
        self.apply_credentials(creds, true);
    }

    /// 静默水合凭据，不触发自动分区补查。
    pub(crate) fn hydrate_credentials(&mut self, creds: EnrichCredentials) {
        self.apply_credentials(creds, false);
    }

    /// 更新凭据并按参数决定是否排队分区补查。
    fn apply_credentials(&mut self, creds: EnrichCredentials, refresh_ranks: bool) {
        let rank_changed = creds.journal_provider != self.credentials.journal_provider
            || creds.journal_api_key != self.credentials.journal_api_key;
        self.credentials = creds;
        if rank_changed {
            self.auto_rank_attempted_venues.clear();
            if refresh_ranks && !self.credentials.journal_api_key.trim().is_empty() {
                self.pending_auto_rank_refresh = true;
            }
        }
    }

    /// 登记刚导入或刚补齐期刊名的文献，待分区自动补查处理。
    pub(crate) fn queue_auto_rank_paper(&mut self, id: PaperId) {
        self.pending_rank_papers.insert(id);
        self.pending_auto_rank_refresh = true;
    }

    /// 取出待自动补查分区的文献集合。
    pub(crate) fn take_pending_rank_papers(&mut self) -> HashSet<PaperId> {
        std::mem::take(&mut self.pending_rank_papers)
    }

    /// 判断并登记本轮已自动尝试查询的期刊名（防止会议或无分区期刊死循环）。
    pub(crate) fn mark_auto_rank_venue(&mut self, venue_key: String) -> bool {
        self.auto_rank_attempted_venues.insert(venue_key)
    }

    /// 切库时重置自动分区补查队列、跳过表与暂存事件。
    pub(crate) fn clear_auto_rank_state(&mut self) {
        self.pending_auto_rank_refresh = false;
        self.pending_rank_papers.clear();
        self.auto_rank_attempted_venues.clear();
        self.deferred_events.clear();
    }

    /// 读取当前生效凭据引用。
    pub fn credentials(&self) -> &EnrichCredentials { &self.credentials }

    /// 覆盖 OA PDF 下载 URL 安全策略（默认 `PublicHttpsOnly`，仅集成测试可切为 `HttpsOrLocalhost`）。
    pub fn set_oa_url_policy(&mut self, policy: UrlPolicy) { self.oa_url_policy = policy; }

    /// 异步启动「添加文献」单篇 DOI / arXiv / 标题在线检索。
    pub fn start_single_lookup(&self, query: String) {
        let client = Arc::clone(&self.client);
        let creds = self.credentials.clone();
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            let res = lookup_metadata(client.as_ref(), &query, &creds).map(Box::new);
            let _ = tx.send(EnrichEvent::SingleLookup { query, result: res });
            wake_ui(&waker);
        });
    }

    /// 异步启动单篇文献开放获取 PDF 下载（`d-fetch-pdf`）。
    pub fn start_fetch_oa_pdf(&mut self, paper: PaperSnapshot, pdf_dir: PathBuf, mut access: PdfAccess) {
        if let Some(token) = self.oa_cancel.take() { token.cancel(); }
        let cancel = CancelToken::new();
        self.oa_cancel = Some(cancel.clone());
        let paper_id = paper.id.as_str().to_owned();
        access.allow_loopback = self.oa_url_policy == UrlPolicy::HttpsOrLocalhost;
        let mock = access.allow_loopback.then(|| self.client.clone());
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            let result = download(&paper, &pdf_dir, &access, mock, &cancel, true);
            if !cancel.is_cancelled() && tx.send(EnrichEvent::OaPdfFetched { paper_id, result }).is_ok() {
                wake_ui(&waker);
            }
        });
    }

    /// 启动可中断后台批量补全（仅处理缺摘要/DOI/期刊/年份的文献，支持断点续跑）。
    pub fn start_batch(&mut self, papers: Vec<PaperSnapshot>, creds: EnrichCredentials) -> usize {
        self.launch_batch(papers, creds, false, false)
    }

    /// 显式重查选定题录。
    pub(crate) fn start_forced_batch(&mut self, papers: Vec<PaperSnapshot>, creds: EnrichCredentials) -> usize {
        self.launch_batch(papers, creds, false, true)
    }

    /// 读取当前文献库的尝试台账。
    pub(crate) fn use_attempt_ledger(&mut self, root: Option<&Path>) -> Result<(),String> {
        self.attempted.use_library(root, now_millis())
    }

    /// 查询尚未落地的结果是否已被取消。
    pub(crate) fn batch_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(CancelToken::is_cancelled)
    }

    /// 中断正在进行的批量补全（已命中结果会保留在库中，下次从断点继续）。
    pub fn cancel_batch(&mut self) {
        if let Some(tok) = &self.cancel { tok.cancel(); }
        self.pause_batch(false);
    }

    /// 记录当前已处理版本。
    pub fn mark_attempted(&mut self, paper: &PaperSnapshot) -> Result<(), String> {
        self.attempted.mark(paper, now_millis())
    }

    /// 库切换时丢弃内存状态。
    pub fn reset_checkpoint(&mut self) {
        self.attempted = Default::default();
        self.cancel = None;
        self.add_lookup_baseline = None;
    }

    /// 批次结束后释放取消令牌。
    pub(crate) fn finish_batch(&mut self) {
        self.cancel = None;
        self.attempted.close();
    }

    /// 查询单篇文献期刊分区（7 天内已查项自动跳过）。
    pub fn query_journal_rank_now(
        &self,
        paper: &PaperSnapshot,
        jcfg: &JournalRankConfig,
    ) -> Result<Option<JournalRankSnapshot>, String> {
        query_journal_rank_with_cooldown(self.client.as_ref(), paper, jcfg, now_millis())
    }

    /// 同步在途时仅暂存写库类补全事件，不阻塞单篇查词与状态更新。
    pub(crate) fn drain_ready_events(&mut self, defer_db_writes: bool) -> Vec<EnrichEvent> {
        let mut out = if defer_db_writes { Vec::new() } else { self.deferred_events.drain(..).collect() };
        while let Ok(ev) = self.rx.try_recv() {
            let db_write = matches!(ev, EnrichEvent::PaperPatched { .. }
                | EnrichEvent::Bookmark { .. } | EnrichEvent::OaPdfFetched { result: Ok(_), .. });
            if defer_db_writes && db_write { self.deferred_events.push_back(ev); } else { out.push(ev); }
        }
        out
    }

    /// 非阻塞拉取后台补全与 OA PDF 下载事件。
    pub fn drain_events(&mut self) -> Vec<EnrichEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() { out.push(ev); }
        out
    }
}

/// 唤醒主窗口消费队列。
fn wake_ui(waker: &SharedWaker) {
    if let Ok(guard) = waker.lock() && let Some(w) = guard.as_ref() {
        w.wake();
    }
}
