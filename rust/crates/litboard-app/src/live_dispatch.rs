//! 外部集成运行时组合与动作分发：串联扩展桥、Word 写作/.docx 导出、在线补全/OA PDF 与真实更新检查。

use crate::live_bridge::LiveBridgeManager;
#[path = "pdf_export.rs"]
mod pdf_export;
#[path = "file_dispatch.rs"]
mod file_dispatch;
#[path = "live_word_dispatch.rs"]
mod word_dispatch;
use crate::live_enrich::{EnrichCredentials, EnrichHttpClient, LiveEnrichService};
#[path = "live_graph_dispatch.rs"]
mod graph_dispatch;
use crate::live_update::LiveUpdateService;
use crate::live_word::LiveWordService;
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use litboard_integrations::WordBridgeTransport;
use litboard_net::UrlPolicy;
use litboard_platform::ClipboardAction;
use litboard_types::PaperId;
use litboard_ui::IntegrationAction;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 挂接于 `AppState` 的外部集成运行时集合。
pub struct IntegrationRuntime {
    pub(crate) pending_pdf_export: Vec<(PathBuf, String)>,
    pub(crate) pending_export: Option<crate::export_scope::PendingExport>,
    pub(crate) folder_import: Option<crate::folder_ops::folder_import::FolderImportJob>,
    #[doc = "浏览器扩展回环服务管理器。"] pub bridge: LiveBridgeManager,
    #[doc = "Word 写作 COM 协议服务。"] pub word: LiveWordService,
    #[doc = "在线元数据检索、批量补全与 OA PDF 下载服务。"] pub enrich: LiveEnrichService,
    #[doc = "GitHub Releases 非阻塞在线更新检查服务。"] pub updater: LiveUpdateService,
    #[doc = "与 `LitBoardApp` 共享的 CPUI 唤醒器槽位。"] pub waker: SharedWaker,
    #[doc = "可选真实库目录（用于读取 `research.db` 与保存 OA PDF）。"] pub library_dir: Option<PathBuf>,
}

impl IntegrationRuntime {
    /// 初始化外部集成运行时。
    pub fn new(config_dir: Option<&Path>, library_dir: Option<&Path>) -> Self {
        let waker: SharedWaker = Arc::new(Mutex::new(None));
        Self {
            pending_pdf_export: Vec::new(), pending_export: None, folder_import: None,
            bridge: LiveBridgeManager::new(config_dir, library_dir, Arc::clone(&waker)),
            word: LiveWordService::new_system(config_dir),
            enrich: LiveEnrichService::new(Arc::clone(&waker)),
            updater: LiveUpdateService::new(Arc::clone(&waker)),
            waker, library_dir: library_dir.map(Path::to_path_buf),
        }
    }
}

impl AppState {
    /// 将主事件循环 `Waker` 写入共享槽，供后台线程主动唤醒空闲窗口。
    pub fn set_shared_waker(&self, waker: cpui::Waker) {
        if let Ok(mut guard) = self.integrations.waker.lock() { *guard = Some(waker); }
    }

    /// 暴露扩展桥管理器可变引用（供端到端集成测试启停端口 0 与校验令牌）。
    pub fn bridge_manager_mut(&mut self) -> &mut LiveBridgeManager { &mut self.integrations.bridge }

    /// 替换 Word 传输后端（供集成测试注入 `MockWordTransport`）。
    pub fn set_word_transport(&mut self, transport: Box<dyn WordBridgeTransport + Send>) {
        self.integrations.word = LiveWordService::with_transport(transport);
        self.integrations.word.set_config_dir(self.settings_rt.config_dir.clone());
        self.restore_word_doc_style();
        self.sync_word_view();
    }

    /// 覆盖 Word 在线 CSL 样式抓取基址与安全策略（供离线测试使用）。
    pub fn set_csl_fetch_override(&mut self, base_url: String, policy: UrlPolicy) {
        self.integrations.word.set_csl_fetch_override(base_url, policy);
    }

    /// 替换在线元数据补全 HTTP 客户端（供离线集成测试注入模拟客户端）。
    pub fn set_enrich_client(&mut self, client: Arc<dyn EnrichHttpClient>) { self.integrations.enrich.set_client(client); }

    /// 替换 GitHub Releases 更新检查 HTTP 客户端（供测试注入模拟版本响应）。
    pub fn set_update_client(&mut self, client: Arc<dyn EnrichHttpClient>) { self.integrations.updater.set_client(client); }

    /// 设置在线补全凭据（OpenAlex 礼貌池邮箱/Key、S2 Key、期刊分区服务商与 Key）。
    pub fn set_enrich_credentials(&mut self, creds: EnrichCredentials) {
        self.integrations.enrich.set_credentials(creds);
    }

    /// 覆盖 OA PDF 下载 URL 策略（默认公网 HTTPS；仅集成测试可允许 `127.0.0.1`）。
    pub fn set_oa_url_policy(&mut self, policy: UrlPolicy) { self.integrations.enrich.set_oa_url_policy(policy); }

    /// 同步最新工作区快照与集成子视图到 `UiViewState` 与桥接只读缓存。
    pub(crate) fn sync_integrations_projection(&mut self) {
        let ws = self.workspace_ref();
        self.integrations.bridge.sync_workspace(ws, self.view.selected_folder.as_deref());
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
        self.sync_word_view();
    }

    /// 提交新增文献并一并落盘在线检索回填的摘要。
    pub(crate) fn submit_add_paper_with_abstract(&mut self, draft: litboard_ui::AddPaperDraft, fx: &mut DispatchEffects) {
        let abs = self.view.integrations.enrich.add_abstract.clone();
        self.handle_add_paper(draft, &abs, fx);
    }

    /// 分发外部集成动作。
    pub(crate) fn dispatch_integration(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::DropFilesIntoFolder { folder_id, paths } => self.handle_folder_drop(folder_id, paths, fx),
            IntegrationAction::DropFilesOnAgent(paths) => self.handle_agent_drop(paths, fx),
            IntegrationAction::CancelFolderImport => self.cancel_folder_import(fx),
            IntegrationAction::ToggleBridgeEnabled(en) => self.handle_bridge_toggle(en, fx),
            IntegrationAction::CopyBridgeToken => crate::settings_dispatch::secrets::copy_value(self.integrations.bridge.token().to_owned(), fx),
            IntegrationAction::RegenerateBridgeToken => self.handle_bridge_regen(fx),
            other => self.dispatch_word_or_online(other, fx),
        }
    }

    /// 分发在线检索、升级和导出动作。
    fn dispatch_online_or_export(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::RequestPdfExport => self.request_pdf_export(fx),
            IntegrationAction::ExportPdfsTo(path) => self.export_pdfs_to(path),
            IntegrationAction::RequestLibraryExport(fmt) => self.request_scoped_export(self.dialog_export_target(), Some(fmt), fx),
            IntegrationAction::RequestScopedExport(target, fmt) => self.request_scoped_export(target, fmt, fx),
            IntegrationAction::CancelLibraryExport => self.integrations.pending_export = None,
            IntegrationAction::ExportLibraryTo(fmt, path) => self.export_library_to(fmt, &path, fx),
            IntegrationAction::InstallUpdate => self.start_installer(fx),
            IntegrationAction::DownloadUpdate => self.start_update_download(fx),
            IntegrationAction::SkipUpdateVersion(ver) => self.skip_update_version(ver, fx),
            action @ (IntegrationAction::LookupAddPaperOnline(_) | IntegrationAction::StartBatchEnrich
            | IntegrationAction::ForceBatchEnrich | IntegrationAction::EnrichPapers { .. }
            | IntegrationAction::CancelBatchEnrich | IntegrationAction::ToggleEnrichPause
            | IntegrationAction::RefreshVisibleRanks | IntegrationAction::QuerySelectedJournalRank) => self.dispatch_metadata_action(action, fx),
            action @ (IntegrationAction::OpenCitationGraph | IntegrationAction::OpenCitationGraphForPapers(_)
            | IntegrationAction::OpenCitationGraphForFolder(_) | IntegrationAction::RebuildCitationGraph { .. }
            | IntegrationAction::SelectGraphNode(_) | IntegrationAction::RequestExportGraphHtml
            | IntegrationAction::ExportGraphHtmlTo(_)) => self.dispatch_graph(action, fx),
            IntegrationAction::RequestExportWordDocx => { fx.open_docx_export_dialog = true; }
            IntegrationAction::ExportWordDocxTo(path) => self.handle_export_word_docx(&path, fx),
            IntegrationAction::FetchPaperOaPdf(pid) => self.handle_fetch_oa_pdf(&pid, fx),
            IntegrationAction::OpenUpdateReleaseUrl => self.handle_open_release_url(fx),
            _ => unreachable!("Word 及扩展桥动作已分发"),
        }
    }

    /// 启停浏览器扩展回环接收服务。
    fn handle_bridge_toggle(&mut self, enabled: bool, fx: &mut DispatchEffects) {
        match self.integrations.bridge.set_enabled(enabled) {
            Ok(()) => {
                let ep = self.integrations.bridge.to_view_state().endpoint;
                fx.toast = Some(if enabled {
                    format!("浏览器扩展服务已启动：{ep}")
                } else { "浏览器扩展服务已停止".into() });
            }
            Err(err) => fx.toast = Some(err),
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
    }

    /// 重置浏览器扩展访问令牌并复制到剪贴板。
    fn handle_bridge_regen(&mut self, fx: &mut DispatchEffects) {
        match self.integrations.bridge.regenerate_token() {
            Ok(()) => {
                fx.clipboard = Some(ClipboardAction::CopyText(self.integrations.bridge.token().to_owned()));
                fx.toast = Some("已重置高熵令牌并复制到剪贴板".into());
            }
            Err(err) => fx.toast = Some(err),
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
    }

    /// 分发题录与期刊分区补全动作。
    fn dispatch_metadata_action(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::LookupAddPaperOnline(q) => self.handle_online_lookup(q, fx),
            IntegrationAction::StartBatchEnrich => self.handle_start_batch_enrich(None, false, fx),
            IntegrationAction::ForceBatchEnrich => self.handle_start_batch_enrich(None, true, fx),
            IntegrationAction::EnrichPapers { ids, force } => self.handle_start_batch_enrich(Some(&ids), force, fx),
            IntegrationAction::CancelBatchEnrich => self.handle_cancel_batch_enrich(fx),
            IntegrationAction::ToggleEnrichPause => self.toggle_enrich_pause(),
            IntegrationAction::RefreshVisibleRanks => self.start_rank_refresh(false, fx),
            IntegrationAction::QuerySelectedJournalRank => self.start_rank_refresh(true, fx),
            _ => unreachable!("非补全动作"),
        }
    }

    /// 联网检索 DOI / arXiv / 标题补全添加弹窗字段。
    fn handle_online_lookup(&mut self, query: String, fx: &mut DispatchEffects) {
        if query.trim().is_empty() { fx.toast = Some(litboard_ui::research_view::t(self.view.language,
                "请先输入 DOI、arXiv ID、PMID、ISBN 或论文标题", "Enter a DOI, arXiv ID, PMID, ISBN, or title.").into());
            return; }
        if self.view.integrations.enrich.add_lookup_busy { return; }
        self.integrations.enrich.set_credentials(self.current_enrich_credentials());
        self.integrations.enrich.add_lookup_baseline = Some((self.view.add_draft.clone(),
            self.view.integrations.enrich.add_abstract.clone(), self.view.add_dialog_open, query.clone()));
        self.view.integrations.enrich.add_lookup_busy = true;
        let query_text = query.trim();
        self.view.integrations.enrich.add_lookup_status = if self.view.language == litboard_ui::UiLanguage::EnUs {
            format!("Looking up “{query_text}”…")
        } else { format!("正在联网检索「{query_text}」…") };
        self.integrations.enrich.start_single_lookup(query);
    }

    /// 启动后台批量元数据补全。
    fn handle_start_batch_enrich(&mut self, ids: Option<&[PaperId]>, force: bool, fx: &mut DispatchEffects) {
        if self.view.integrations.enrich.running { return; }
        if let Err(err) = self.integrations.enrich.use_attempt_ledger(self.library_dir.as_deref()) {
            self.view.status_banner = Some(format!("无法读取补全尝试台账：{err}"));
        }
        let papers: Vec<_> = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()
            && ids.is_none_or(|ids| ids.contains(&p.id))
            && (!force || ids.is_some() || crate::live_enrich::needs_metadata_enrich(p))).cloned().collect();
        let missing = papers.iter().any(crate::live_enrich::needs_metadata_enrich);
        let creds = self.current_enrich_credentials();
        let total = if force { self.integrations.enrich.start_forced_batch(papers, creds) }
            else { self.integrations.enrich.start_batch(papers, creds) };
        if total == 0 {
            self.integrations.enrich.finish_batch();
            if missing { fx.toast = Some("待补文献均在 24 小时内尝试过，可选择强制重查".into()); }
            else if ids.is_none() {
                let offline = self.enrich_missing_fields_offline();
                self.rebuild_projection();
                fx.toast = Some(format!("文献元数据已完整（本地规范化 {offline} 篇）"));
            } else { fx.toast = Some("所选文献元数据已完整".into()); }
            return;
        }
        self.begin_metadata_progress(total, fx);
    }

    /// 初始化当前补全批次的进度。
    fn begin_metadata_progress(&mut self, total: usize, fx: &mut DispatchEffects) {
        let e = &mut self.view.integrations.enrich;
        e.paused = false; e.ranks_only = false;
        e.running = true; e.done = 0; e.total = total; e.updated = 0;
        e.status_text = format!("后台批量补全中（0/{total}）…");
        fx.toast = Some(format!("已启动后台批量补全，共 {total} 篇待补文献"));
    }

    /// 请求中断后台批量补全并保留已命中结果。
    fn handle_cancel_batch_enrich(&mut self, fx: &mut DispatchEffects) {
        self.integrations.enrich.cancel_batch();
        self.view.integrations.enrich.status_text = "正在中断补全并保留已命中结果…".into();
        fx.toast = Some("已请求中断批量补全，已补全条目将保留".into());
    }

    /// 按当前可见范围或选中行后台补查分区。
    fn start_rank_refresh(&mut self, single: bool, fx: &mut DispatchEffects) {
        if self.view.integrations.enrich.running { return; }
        let creds = self.current_enrich_credentials();
        if creds.journal_api_key.trim().is_empty() { fx.toast = Some("请先配置期刊分区服务商 API Key".into()); return; }
        let selected = self.view.selected_paper().map(|p| &p.id);
        if single && selected.is_none() { fx.toast = Some("请先选中一篇文献".into()); return; }
        let ids: std::collections::HashSet<_> = self.view.visible_papers.iter().map(|p| &p.id)
            .filter(|id| !single || Some(*id) == selected).collect();
        let papers = self.workspace_ref().papers.iter().filter(|p| ids.contains(&p.id)).cloned().collect();
        let total = self.integrations.enrich.start_rank_batch(papers, creds);
        if total == 0 { fx.toast = Some("没有缺失或超过 7 天未更新的期刊分区".into()); return; }
        let e = &mut self.view.integrations.enrich;
        e.ranks_only = true;
        e.running = true;
        e.paused = false;
        e.done = 0;
        e.total = total;
        e.updated = 0;
        e.status_text = format!("正在补查期刊分区，共 {total} 篇文献");
        fx.toast = Some(e.status_text.clone());
    }

    /// 保留队列，从下一次请求起暂停。
    fn toggle_enrich_pause(&mut self) {
        let e = &mut self.view.integrations.enrich;
        if !e.running { return; }
        e.paused = !e.paused;
        self.integrations.enrich.pause_batch(e.paused);
        let state = if e.paused { "已暂停" } else { "继续处理" };
        e.status_text = format!("{state} · {}/{}", e.done, e.total);
    }

    /// 为指定文献后台下载开放获取 PDF 附件。
    fn handle_fetch_oa_pdf(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        self.integrations.enrich.set_credentials(self.current_enrich_credentials());
        let pdf_dir = self.integrations.library_dir.as_deref().map(|d| d.join("pdfs"))
            .unwrap_or_else(|| std::env::temp_dir().join("litboard-oa-pdfs"));
        self.view.integrations.enrich.pdf_fetching_id = Some(pid.as_str().to_owned());
        let mut access = crate::agent_runtime::agent_worker_tools::pdf_access(self);
        let creds = self.integrations.enrich.credentials();
        access.openalex_email.clone_from(&creds.openalex_email);
        access.openalex_key.clone_from(&creds.openalex_api_key);
        access.s2_api_key.clone_from(&creds.s2_api_key);
        self.integrations.enrich.start_fetch_oa_pdf(paper, pdf_dir, access);
        fx.toast = Some("正在后台检索并下载开放获取 PDF…".into());
    }

    /// 组装当前在线补全凭据。
    fn current_enrich_credentials(&self) -> EnrichCredentials {
        self.integrations.enrich.credentials().clone()
    }
}
