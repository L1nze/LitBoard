//! 外部集成运行时组合与动作分发：串联扩展桥、Word 写作/.docx 导出、在线补全/OA PDF 与真实更新检查。

use crate::actions_library::now_millis;
use crate::app_settings::save_settings_atomic;
use crate::live_bridge::LiveBridgeManager;
use crate::live_docx::write_refreshable_docx;
use crate::live_enrich::{EnrichCredentials, EnrichHttpClient, LiveEnrichService};
use crate::live_graph::{build_workspace_citation_graph, export_citation_graph_html};
use crate::live_update::{APP_CURRENT_VERSION, LiveUpdateService};
use crate::live_word::LiveWordService;
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use litboard_integrations::{CitationStyleKind, JournalRankProvider, WordBridgeTransport};
use litboard_net::UrlPolicy;
use litboard_platform::{ClipboardAction, UpdateStatus, open_external_url};
use litboard_types::PaperId;
use litboard_ui::{IntegrationAction, WordStyleOption};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 挂接于 `AppState` 的外部集成运行时集合。
pub struct IntegrationRuntime {
    #[doc = "浏览器扩展回环服务管理器。"] pub bridge: LiveBridgeManager,
    #[doc = "Word 写作 COM 协议服务。"] pub word: LiveWordService,
    #[doc = "在线元数据检索、批量补全与 OA PDF 下载服务。"] pub enrich: LiveEnrichService,
    #[doc = "GitHub Releases 非阻塞在线更新检查服务。"] pub updater: LiveUpdateService,
    #[doc = "与 `LitBoardApp` 共享的 CPUI 唤醒器槽位。"] pub waker: SharedWaker,
    #[doc = "可选真实库目录（用于读取 `research.db` 与保存 OA PDF）。"] pub library_dir: Option<PathBuf>,
}

impl IntegrationRuntime {
    /// 初始化外部集成运行时（真实库模式持久化桥接令牌，合成模式纯内存）。
    pub fn new(config_dir: Option<&Path>, library_dir: Option<&Path>) -> Self {
        let waker: SharedWaker = Arc::new(Mutex::new(None));
        Self {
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
        let e = &mut self.view.integrations.enrich;
        e.openalex_email = creds.openalex_email.clone();
        e.openalex_api_key = creds.openalex_api_key.clone();
        e.s2_api_key = creds.s2_api_key.clone();
        e.journal_provider = match creds.journal_provider { JournalRankProvider::EasyScholar => "easyscholar".into(), JournalRankProvider::SciGreat => "scigreat".into() };
        e.journal_api_key = creds.journal_api_key.clone();
        self.integrations.enrich.set_credentials(creds);
    }

    /// 覆盖 OA PDF 下载 URL 策略（默认公网 HTTPS；仅集成测试可允许 `127.0.0.1`）。
    pub fn set_oa_url_policy(&mut self, policy: UrlPolicy) { self.integrations.enrich.set_oa_url_policy(policy); }

    /// 启动非阻塞 GitHub Releases 在线更新检查。
    pub(crate) fn start_live_update_check(&mut self, fx: &mut DispatchEffects) {
        self.update_status = UpdateStatus::Checking;
        self.view.update_status_text = "正在检查更新…".into();
        self.integrations.updater.start_check(APP_CURRENT_VERSION);
        fx.toast = Some("正在后台检查 GitHub 最新版本…".into());
    }

    /// 同步最新工作区快照与集成子视图到 `UiViewState` 与桥接只读缓存。
    pub(crate) fn sync_integrations_projection(&mut self) {
        let ws = self.workspace_ref();
        self.integrations.bridge.sync_workspace(ws, self.view.selected_folder.as_deref());
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
        self.sync_word_view();
    }

    /// 提交新增文献并一并落盘在线检索回填的摘要。
    pub(crate) fn submit_add_paper_with_abstract(&mut self, draft: litboard_ui::AddPaperDraft, fx: &mut DispatchEffects) {
        let abs = std::mem::take(&mut self.view.integrations.enrich.add_abstract);
        let prev_len = self.workspace_ref().papers.len();
        self.handle_add_paper(draft, fx);
        if !abs.trim().is_empty() && self.workspace_ref().papers.len() > prev_len
            && let Some(mut added) = self.workspace_ref().papers.last().cloned()
        {
            added.abstract_text = abs.trim().to_owned();
            self.upsert_paper_and_persist(added);
        }
    }

    /// 分发全部 `IntegrationAction` 外部集成意图动作。
    pub(crate) fn dispatch_integration(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::ToggleBridgeEnabled(en) => self.handle_bridge_toggle(en, fx),
            IntegrationAction::CopyBridgeToken => self.copy_text_effect("bridge:copy-token", self.integrations.bridge.token().to_owned(), fx),
            IntegrationAction::RegenerateBridgeToken => self.handle_bridge_regen(fx),
            IntegrationAction::OpenWordDialog => { self.view.integrations.word.open = true; let _ = self.integrations.word.detect_documents(); self.restore_word_doc_style(); self.sync_word_view(); }
            IntegrationAction::DetectWordDocs => { let r = self.integrations.word.detect_documents(); self.restore_word_doc_style(); self.sync_word_view(); if let Err(e) = r { fx.toast = Some(e); } }
            IntegrationAction::SelectWordDoc(id) => { self.integrations.word.select_doc(id); self.restore_word_doc_style(); self.sync_word_view(); }
            IntegrationAction::SelectWordStyle(st) => { self.integrations.word.select_style(st); self.remember_word_doc_style(); self.sync_word_view(); }
            IntegrationAction::RequestImportCslDialog => { fx.open_csl_dialog = true; }
            IntegrationAction::SetCustomCslPath(path) => { self.integrations.word.set_custom_csl(path); self.remember_word_doc_style(); self.sync_word_view(); }
            IntegrationAction::FetchOnlineCslStyle(id) => self.handle_fetch_online_csl(&id, fx),
            IntegrationAction::WordInsertCitation => self.handle_word_insert(fx),
            IntegrationAction::WordInsertSelectedCitations(ids) => self.handle_word_insert_selected(&ids, fx),
            IntegrationAction::WordRefreshCitations => self.handle_word_op(WordOp::Refresh, fx),
            IntegrationAction::WordInsertBibliography => self.handle_word_op(WordOp::Bibliography, fx),
            IntegrationAction::WordUnlinkCopy => self.handle_word_op(WordOp::Unlink, fx),
            IntegrationAction::WordConvertZotero => self.handle_word_op(WordOp::ConvertZotero, fx),
            IntegrationAction::LookupAddPaperOnline(q) => self.handle_online_lookup(q, fx),
            IntegrationAction::StartBatchEnrich => self.handle_start_batch_enrich(fx),
            IntegrationAction::CancelBatchEnrich => self.handle_cancel_batch_enrich(fx),
            IntegrationAction::QuerySelectedJournalRank => self.handle_query_journal_rank(fx),
            IntegrationAction::OpenCitationGraph => { let (d, m) = (self.view.integrations.graph.depth, self.view.integrations.graph.max_nodes); self.rebuild_citation_graph(d, m); }
            IntegrationAction::RebuildCitationGraph { depth, max_nodes } => self.rebuild_citation_graph(depth, max_nodes),
            IntegrationAction::SelectGraphNode(id) => { self.view.integrations.graph.selected_node_id = id; }
            IntegrationAction::RequestExportGraphHtml => { fx.open_graph_export_dialog = true; }
            IntegrationAction::ExportGraphHtmlTo(path) => self.handle_export_graph_html(&path, fx),
            IntegrationAction::RequestExportWordDocx => { fx.open_docx_export_dialog = true; }
            IntegrationAction::ExportWordDocxTo(path) => self.handle_export_word_docx(&path, fx),
            IntegrationAction::FetchPaperOaPdf(pid) => self.handle_fetch_oa_pdf(&pid, fx),
            IntegrationAction::OpenUpdateReleaseUrl => self.handle_open_release_url(fx),
        }
    }

    /// 同步 Word 视图投影并保留弹窗本地多选与输入草稿。
    fn sync_word_view(&mut self) { self.view.integrations.word = self.integrations.word.to_view_state(&self.view.integrations.word); }

    /// 按当前选中的 Word 文档路径还原上次记忆的 CSL 样式。
    fn restore_word_doc_style(&mut self) {
        let doc = self.integrations.word.selected_doc_id().to_owned();
        if let Some(key) = self.settings.word_doc_styles.get(&doc).cloned() { self.integrations.word.apply_style_key(&key); }
    }

    /// 将当前 Word 文档的 CSL 样式持久化到 `AppSettings::word_doc_styles`。
    fn remember_word_doc_style(&mut self) {
        let doc = self.integrations.word.selected_doc_id().to_owned();
        if !doc.is_empty() {
            self.settings.word_doc_styles.insert(doc, self.integrations.word.current_style_key());
            let _ = save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
        }
    }

    /// 从 Zotero 在线样式库获取并缓存 CSL 文件，同时按文档记忆。
    fn handle_fetch_online_csl(&mut self, style_id: &str, fx: &mut DispatchEffects) {
        let res = self.integrations.word.fetch_online_csl_style(style_id);
        if res.is_ok() { self.remember_word_doc_style(); }
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 按多选引文选择器的勾选顺序插入 Word RTF 引文。
    fn handle_word_insert_selected(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        let papers: Vec<_> = ids.iter().filter_map(|id| self.workspace_ref().papers.iter().find(|p| &p.id == id).cloned()).collect();
        let res = self.integrations.word.insert_citations(&papers);
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 启停浏览器扩展回环接收服务。
    fn handle_bridge_toggle(&mut self, enabled: bool, fx: &mut DispatchEffects) {
        match self.integrations.bridge.set_enabled(enabled) {
            Ok(()) => { let ep = self.integrations.bridge.to_view_state().endpoint; fx.toast = Some(if enabled { format!("浏览器扩展服务已启动：{ep}") } else { "浏览器扩展服务已停止".into() }); }
            Err(err) => fx.toast = Some(err),
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
    }

    /// 重置浏览器扩展访问令牌并复制到剪贴板。
    fn handle_bridge_regen(&mut self, fx: &mut DispatchEffects) {
        match self.integrations.bridge.regenerate_token() {
            Ok(()) => { fx.clipboard = Some(ClipboardAction::CopyText(self.integrations.bridge.token().to_owned())); fx.toast = Some("已重置高熵令牌并复制到剪贴板".into()); }
            Err(err) => fx.toast = Some(err),
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
    }

    /// 在 Word 中插入当前选中行引文。
    fn handle_word_insert(&mut self, fx: &mut DispatchEffects) {
        let selected: Vec<_> = self.view.selected_paper().and_then(|row| self.workspace_ref().papers.iter().find(|p| p.id == row.id).cloned()).into_iter().collect();
        let res = self.integrations.word.insert_citations(&selected);
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 执行 Word 刷新、参考文献表、解除关联或 Zotero 转换操作。
    fn handle_word_op(&mut self, op: WordOp, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        let res = match op {
            WordOp::Refresh => self.integrations.word.refresh_citations(&ws),
            WordOp::Bibliography => self.integrations.word.insert_bibliography(&ws),
            WordOp::Unlink => self.integrations.word.unlink_copy(),
            WordOp::ConvertZotero => self.integrations.word.convert_zotero_document(&ws),
        };
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 联网检索 DOI / arXiv / 标题补全添加弹窗字段。
    fn handle_online_lookup(&mut self, query: String, fx: &mut DispatchEffects) {
        if query.trim().is_empty() { fx.toast = Some("请先输入 DOI、arXiv ID 或论文标题".into()); return; }
        self.integrations.enrich.set_credentials(self.current_enrich_credentials());
        self.view.integrations.enrich.add_lookup_busy = true;
        self.view.integrations.enrich.add_lookup_status = format!("正在联网检索「{}」…", query.trim());
        self.integrations.enrich.start_single_lookup(query);
    }

    /// 启动后台批量元数据补全。
    fn handle_start_batch_enrich(&mut self, fx: &mut DispatchEffects) {
        if self.view.integrations.enrich.running { return; }
        let total = self.integrations.enrich.start_batch(self.workspace_ref().papers.clone(), self.current_enrich_credentials());
        if total == 0 {
            let offline = self.enrich_missing_fields_offline();
            self.rebuild_projection();
            fx.toast = Some(format!("文献元数据已完整（本地规范化 {offline} 篇）"));
            return;
        }
        let e = &mut self.view.integrations.enrich;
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

    /// 查询当前选中文献期刊分区并落盘。
    fn handle_query_journal_rank(&mut self, fx: &mut DispatchEffects) {
        let Some(row) = self.view.selected_paper().cloned() else { fx.toast = Some("请先选中一篇文献".into()); return; };
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| p.id == row.id).cloned() else { return };
        let jcfg = self.current_enrich_credentials().journal_config();
        if jcfg.api_key.trim().is_empty() { fx.toast = Some("请先配置期刊分区服务商 API Key".into()); return; }
        match self.integrations.enrich.query_journal_rank_now(&paper, &jcfg) {
            Ok(Some(rank)) => { paper.journal_rank = Some(rank); paper.journal_rank_checked_at = Some(now_millis()); self.upsert_paper_and_persist(paper); fx.toast = Some("期刊分区已更新并落盘".into()); }
            Ok(None) => fx.toast = Some("7 天内已核验过该期刊分区，已自动跳过".into()),
            Err(e) => fx.toast = Some(format!("期刊分区查询失败：{e}")),
        }
    }

    /// 为指定文献后台下载开放获取 PDF 附件。
    fn handle_fetch_oa_pdf(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        self.integrations.enrich.set_credentials(self.current_enrich_credentials());
        let pdf_dir = self.integrations.library_dir.as_deref().map(|d| d.join("pdfs")).unwrap_or_else(|| std::env::temp_dir().join("litboard-oa-pdfs"));
        self.view.integrations.enrich.pdf_fetching_id = Some(pid.as_str().to_owned());
        self.integrations.enrich.start_fetch_oa_pdf(paper, pdf_dir);
        fx.toast = Some("正在后台检索并下载开放获取 PDF…".into());
    }

    /// 导出带可刷新引文域的 `.docx` 文档。
    fn handle_export_word_docx(&mut self, path: &str, fx: &mut DispatchEffects) {
        let style = match self.view.integrations.word.style { WordStyleOption::Gbt7714 | WordStyleOption::Ieee => CitationStyleKind::Numeric, _ => CitationStyleKind::AuthorYear };
        match write_refreshable_docx(Path::new(path), self.workspace_ref(), style) {
            Ok(n) => fx.toast = Some(format!("已导出 Word（含 {n} 篇可刷新引文域）：{path}")),
            Err(e) => fx.toast = Some(format!("导出 Word 失败：{e}")),
        }
    }

    /// 打开或复制 GitHub Release 更新下载链接。
    fn handle_open_release_url(&mut self, fx: &mut DispatchEffects) {
        let Some(url) = self.view.integrations.update_release_url.clone() else { return };
        if open_external_url(&url).is_ok() { fx.toast = Some(format!("已在浏览器打开下载页：{url}")); } else { self.copy_text_effect("update:copy-url", url, fx); }
    }

    /// 重建引文网络图投影。
    fn rebuild_citation_graph(&mut self, depth: usize, max_nodes: usize) {
        let sel = self.view.selected_paper().map(|p| p.id.as_str().to_owned());
        self.view.integrations.graph = build_workspace_citation_graph(self.workspace_ref(), sel.as_deref(), self.integrations.library_dir.as_deref(), depth, max_nodes);
    }

    /// 导出引文网络离线 HTML 文件。
    fn handle_export_graph_html(&mut self, path: &str, fx: &mut DispatchEffects) {
        match std::fs::write(path, export_citation_graph_html(&self.view.integrations.graph)) {
            Ok(()) => { let m = format!("已导出离线引文网络 HTML：{path}"); self.view.integrations.graph.status_text = m.clone(); fx.toast = Some(m); }
            Err(e) => fx.toast = Some(format!("导出 HTML 失败：{e}")),
        }
    }

    /// 组装当前在线补全凭据。
    fn current_enrich_credentials(&self) -> EnrichCredentials {
        let e = &self.view.integrations.enrich;
        let journal_provider = if e.journal_provider.eq_ignore_ascii_case("easyscholar") { JournalRankProvider::EasyScholar } else { JournalRankProvider::SciGreat };
        EnrichCredentials { openalex_email: e.openalex_email.clone(), openalex_api_key: e.openalex_api_key.clone(), s2_api_key: e.s2_api_key.clone(), journal_provider, journal_api_key: e.journal_api_key.clone() }
    }
}

enum WordOp { Refresh, Bibliography, Unlink, ConvertZotero }
