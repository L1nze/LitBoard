//! `litboard-app` 应用组合根状态、后端服务编排与动作分发总线。

use crate::agent_runtime::AgentBridge;
use crate::app_settings::AppSettings;
use crate::attachment_ops::{NativeOsLauncher, OsAttachmentLauncher};
use crate::auto_housekeeping::HousekeepingState;
use crate::cred_vault::ProtectedFileCredentialStore;
use crate::data_bootstrap::ensure_pre_rust_backup;
use crate::legacy_electron_cfg::migrate_electron_config_if_needed;
use crate::live_dispatch::IntegrationRuntime;
use crate::reader_note_export::ExternalOpenHook;
use crate::reader_services::{FallbackOcrEngine, SavedReadPos, TranslateClient, UreqTranslateClient};
use crate::research_bridge::init_research_db;
use crate::settings_dispatch::SettingsRuntime;
use crate::state_init::{default_view_state, empty_workspace};
use crate::synthetic::build_synthetic_workspace;
use crate::tools_bridge::{LoadedReaderDoc, init_fulltext_store};
use crate::zotero_cloud_job::ZoteroCloudJobRuntime;
use litboard_agent::{PermissionMode, SessionStore};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_ocr::{OcrCancelToken, OcrEngine};
use litboard_platform::{
    ClipboardAction, CredentialStore, DialogRequest, MemoryCredentialStore, UpdateStatus,
    WindowLifecycleState,
};
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_research::SharedResearchDb;
use litboard_search::SharedFulltextStore;
use litboard_types::RequestId;
use litboard_ui::{ThemePreset, UiAction, UiAppearance, UiLanguage, UiViewState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static SYNTH_AGENT_SEQ: AtomicU64 = AtomicU64::new(1);

/// 单次分发产生的平台与界面副作用。
#[derive(Debug, Default)]
pub struct DispatchEffects {
    #[doc = "需要应用的策展主题预设。"] pub theme_preset: Option<ThemePreset>,
    #[doc = "需要应用的外观模式变更。"] pub appearance: Option<UiAppearance>,
    #[doc = "需要应用的语言标签变更。"] pub language: Option<UiLanguage>,
    #[doc = "需要写入系统剪贴板的文本。"] pub clipboard: Option<ClipboardAction>,
    #[doc = "需要弹出的原生文件对话框。"] pub file_dialog: Option<DialogRequest>,
    #[doc = "需要打开 AI 多模态附件选择框（图片/txt/md/pdf）。"] pub open_agent_attach_dialog: bool,
    #[doc = "需要调整界面字体缩放百分比（85–130）。"] pub font_scale_pct: Option<u16>,
    #[doc = "需要打开设置中心目录/文件选择对话框（键名）。"] pub settings_file_dialog: Option<String>,
    #[doc = "需要打开自定义 CSL 样式文件选择框。"] pub open_csl_dialog: bool,
    #[doc = "需要打开离线引文网络 HTML 快照保存框。"] pub open_graph_export_dialog: bool,
    #[doc = "需要打开可刷新引文 Word `.docx` 保存框。"] pub open_docx_export_dialog: bool,
    #[doc = "需要为指定文献弹出本地多附件选择框。"] pub attach_files_for_paper: Option<litboard_types::PaperId>,
    #[doc = "需要打开阅读笔记 Word `.docx` 保存框（标签 ID）。"] pub open_note_docx_tab_id: Option<String>,
    #[doc = "需要展示的轻提示文案。"] pub toast: Option<String>,
    #[doc = "是否确认退出应用。"] pub should_quit: bool,
}

/// 组合根持有的完整应用状态（支持真实 SQLite `WorkspaceService` 或内存合成工作区）。
pub struct AppState {
    #[doc = "真实 SQLite 文献库服务。"] pub(crate) library: Option<WorkspaceService>,
    #[doc = "合成模式下的内存领域快照。"] pub(crate) memory_ws: WorkspaceSnapshot,
    #[doc = "合成模式撤销栈。"] pub(crate) memory_undo: Vec<WorkspaceSnapshot>,
    #[doc = "合成模式重做栈。"] pub(crate) memory_redo: Vec<WorkspaceSnapshot>,
    #[doc = "全文检索引擎（线程安全共享）。"] pub(crate) fulltext: Option<Arc<SharedFulltextStore>>,
    #[doc = "调研库双库句柄（`research.db`，供 AI 调研发现与纯 Rust 引文图视图共享）。"] pub research_db: Option<Arc<SharedResearchDb>>,
    #[doc = "本地配置目录（含 `settings.json` 与 `research/research.db`）。"] pub(crate) config_dir: Option<PathBuf>,
    #[doc = "本地文献库目录（供下载 OA PDF 附件落盘）。"] pub(crate) library_dir: Option<PathBuf>,
    #[doc = "自动维护与退出守卫状态。"] pub(crate) housekeeping: HousekeepingState,
    #[doc = "AI 会话磁盘存储（`litboard-agent`）。"] pub(crate) agent_store: SessionStore,
    #[doc = "后台非阻塞流式 Agent 运行时桥接器。"] pub(crate) agent_bridge: AgentBridge,
    #[doc = "当前 AI 权限模式。"] pub(crate) permission_mode: PermissionMode,
    #[doc = "待随下一条 AI 消息发送的多模态本地附件路径。"] pub(crate) pending_agent_files: Vec<std::path::PathBuf>,
    #[doc = "已打开的 PDF/EPUB 阅读器句柄表。"] pub(crate) open_docs: HashMap<String, LoadedReaderDoc>,
    #[doc = "EPUB 独立朗读控制器（Windows SAPI）。"] pub(crate) epub_tts: crate::epub_ops::EpubTtsController,
    #[doc = "内存模式阅读进度回退表（`readpos:<paper_id>`）。"] pub(crate) memory_readpos: HashMap<String, SavedReadPos>,
    #[doc = "可注入的外部打开文件钩子（无头测试替身）。"] pub(crate) external_open_hook: Option<ExternalOpenHook>,
    #[doc = "可注入的纯 Rust 划词翻译客户端。"] pub(crate) translate_client: Arc<dyn TranslateClient>,
    #[doc = "可注入的 OCR 引擎（用于 `litboard-ocr` 批次识别）。"] pub(crate) ocr_engine: Arc<dyn OcrEngine>,
    #[doc = "当前活跃 OCR 任务的协作取消令牌。"] pub(crate) ocr_cancel_token: Option<OcrCancelToken>,
    #[doc = "可注入的外部程序打开与文件管理器定位启动器。"] pub(crate) os_launcher: Arc<dyn OsAttachmentLauncher>,
    #[doc = "外部集成运行时（浏览器扩展桥、Word 写作、在线补全与引文图）。"] pub(crate) integrations: IntegrationRuntime,
    #[doc = "Zotero 云端 PDF 后台迁移运行时。"] pub(crate) zotero_cloud: ZoteroCloudJobRuntime,
    #[doc = "投射给 `litboard-ui` 的纯视图状态。"] pub view: UiViewState,
    #[doc = "持久化应用设置（4 大分组）。"] pub settings: AppSettings,
    #[doc = "设置中心运行时与云同步计划缓存。"] pub(crate) settings_rt: SettingsRuntime,
    #[doc = "窗口生命周期状态机。"] pub lifecycle: WindowLifecycleState,
    #[doc = "凭据存储后端。"] pub credentials: Box<dyn CredentialStore>,
    #[doc = "当前更新状态。"] pub update_status: UpdateStatus,
    #[doc = "递增序号。"] pub(crate) next_request_seq: u64,
    #[doc = "已分发命令历史。"] pub command_log: Vec<CommandEnvelope>,
}

impl AppState {
    /// 打开真实本地配置目录与 SQLite 文献库目录初始化应用状态。
    pub fn open_library(config_dir: &Path, library_dir: &Path) -> Result<Self, String> {
        Self::open_library_with_bootstrap(config_dir, library_dir, None)
    }

    /// 打开真实目录并接入首次备份、Electron 迁移与自动维护。
    pub fn open_library_with_bootstrap(config_dir: &Path, library_dir: &Path, bootstrap_dir: Option<&Path>) -> Result<Self, String> {
        ensure_pre_rust_backup(library_dir)?;
        let svc = WorkspaceService::open(config_dir, library_dir).map_err(|e| e.to_string())?;
        let research_db = init_research_db(Some(config_dir), Some(library_dir), svc.workspace());
        let credentials: Box<dyn CredentialStore> = Box::new(ProtectedFileCredentialStore::open(config_dir));
        let _ = migrate_electron_config_if_needed(config_dir, library_dir, bootstrap_dir, credentials.as_ref());
        let view = default_view_state(credentials.backend_name());
        let rt = SettingsRuntime::new(config_dir.to_path_buf(), library_dir.to_path_buf());
        let mut state = Self::new_inner(
            Some(svc), empty_workspace(), None, research_db, Some(config_dir.to_path_buf()),
            Some(library_dir.to_path_buf()), SessionStore::at_workspace_root(config_dir), credentials, view, rt,
            IntegrationRuntime::new(Some(config_dir), Some(library_dir)),
        );
        state.housekeeping.bootstrap_dir = bootstrap_dir.map(Path::to_path_buf);
        state.ocr_engine = crate::ocr_ort_bridge::create_default_ocr_engine(config_dir);
        state.hydrate_settings_from_disk();
        state.run_startup_housekeeping();
        state.refresh_agent_panel(None);
        state.rebuild_projection();
        state.refresh_attachment_local_flags();
        Ok(state)
    }

    /// 使用指定数量合成文献初始化应用状态（50k 大库跳过全文本建索引）。
    pub fn with_synthetic_count(count: usize) -> Self {
        let credentials: Box<dyn CredentialStore> = Box::new(MemoryCredentialStore::new());
        let ws = build_synthetic_workspace(count);
        let fulltext = (count <= 500).then(|| init_fulltext_store(None, &ws)).flatten().map(|s| Arc::new(SharedFulltextStore::new(s)));
        let research_db = (count <= 500).then(|| init_research_db(None, None, &ws)).flatten();
        let seq = SYNTH_AGENT_SEQ.fetch_add(1, Ordering::Relaxed);
        let demo_root = std::env::temp_dir().join(format!("litboard-agent-demo-{}-{seq}", std::process::id()));
        let view = default_view_state(credentials.backend_name());
        let rt = SettingsRuntime::new(demo_root.clone(), demo_root.clone());
        let mut state = Self::new_inner(
            None, ws, fulltext, research_db, None, None, SessionStore::at_workspace_root(&demo_root),
            credentials, view, rt, IntegrationRuntime::new(None, None),
        );
        if count <= 500 { state.hydrate_settings_from_disk(); state.refresh_agent_panel(None); }
        state.rebuild_projection();
        state.refresh_attachment_local_flags();
        state
    }

    /// 组装内部字段的统一构造器。
    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        library: Option<WorkspaceService>, memory_ws: WorkspaceSnapshot, fulltext: Option<Arc<SharedFulltextStore>>,
        research_db: Option<Arc<SharedResearchDb>>, config_dir: Option<PathBuf>, library_dir: Option<PathBuf>,
        agent_store: SessionStore, credentials: Box<dyn CredentialStore>, view: UiViewState,
        settings_rt: SettingsRuntime, integrations: IntegrationRuntime,
    ) -> Self {
        Self {
            library, memory_ws, memory_undo: Vec::new(), memory_redo: Vec::new(),
            fulltext, research_db, config_dir, library_dir, housekeeping: HousekeepingState::default(),
            agent_store, agent_bridge: AgentBridge::default(), permission_mode: PermissionMode::Auto,
            pending_agent_files: Vec::new(), open_docs: HashMap::new(),
            epub_tts: crate::epub_ops::EpubTtsController::new(Arc::new(crate::epub_ops::WindowsSapiTtsBackend::new())),
            memory_readpos: HashMap::new(), external_open_hook: None,
            translate_client: Arc::new(UreqTranslateClient::default()), ocr_engine: Arc::new(FallbackOcrEngine),
            ocr_cancel_token: None, os_launcher: Arc::new(NativeOsLauncher), integrations,
            zotero_cloud: ZoteroCloudJobRuntime::default(),
            view, settings: AppSettings::default(), settings_rt,
            lifecycle: WindowLifecycleState::default(), credentials,
            update_status: UpdateStatus::Idle, next_request_seq: 1, command_log: Vec::new(),
        }
    }
    /// 按需懒加载全文检索内存索引（启动时零耗时，首次检索/导入/OCR 时自动初始化）。
    pub(crate) fn ensure_fulltext_loaded(&mut self) {
        if self.fulltext.is_some() { return; }
        let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
        self.fulltext = init_fulltext_store(self.library_dir.as_deref(), ws).map(|s| Arc::new(SharedFulltextStore::new(s)));
    }

    /// 返回当前生效工作区快照只读引用。
    pub(crate) fn workspace_ref(&self) -> &WorkspaceSnapshot {
        self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace)
    }

    /// 生成递增局部序号。
    pub(crate) fn next_seq(&mut self) -> u64 {
        let n = self.next_request_seq;
        self.next_request_seq += 1;
        n
    }

    /// 记录协议命令信封。
    pub(crate) fn record_command(&mut self, channel: &str, payload: &str) {
        let seq = self.next_seq();
        let req_id = RequestId::new(format!("req_{seq}")).expect("req id");
        self.command_log.push(CommandEnvelope::new(req_id, channel, JsonPayload::new(payload)));
    }

    /// 消费单条界面动作并更新应用状态与平台副作用。
    pub fn dispatch(&mut self, action: UiAction) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        match action {
            UiAction::SelectScope(s) => {
                self.view.scope = s;
                self.view.selected_folder = None;
                self.view.gov.checked_ids.clear();
                self.rebuild_projection();
            }
            UiAction::SetStatusFilter(s) => { self.view.status_filter = s; self.rebuild_projection(); }
            UiAction::SetResultView(v) => { self.view.result_view = v; self.rebuild_projection(); }
            UiAction::SelectFolder(f) => {
                if f.is_some() && matches!(self.view.scope, litboard_ui::LibraryScope::Trash | litboard_ui::LibraryScope::Unfiled) {
                    self.view.scope = litboard_ui::LibraryScope::All;
                }
                self.view.selected_folder = f;
                self.rebuild_projection();
            }
            UiAction::ToggleTagFilter(t) => {
                if self.view.scope == litboard_ui::LibraryScope::Trash {
                    self.view.scope = litboard_ui::LibraryScope::All;
                }
                self.view.selected_tag = (self.view.selected_tag.as_deref() != Some(t.as_str())).then_some(t);
                self.rebuild_projection();
            }
            UiAction::ToggleYearFilter(y) => {
                if self.view.scope == litboard_ui::LibraryScope::Trash {
                    self.view.scope = litboard_ui::LibraryScope::All;
                }
                self.view.selected_year = (self.view.selected_year != Some(y)).then_some(y);
                self.rebuild_projection();
            }
            UiAction::ClearAllFilters => self.clear_filters(),
            UiAction::ToggleFulltextSearch => { self.view.fulltext_enabled = !self.view.fulltext_enabled; self.rebuild_projection(); }
            UiAction::SelectPaper(id) => self.handle_select_paper(id),
            UiAction::ToggleDetailDrawer(open) => self.view.detail_drawer_open = open,
            UiAction::SearchChanged(q) => { self.view.search_query = q; self.rebuild_projection(); }
            UiAction::SetThemePreset(p) => self.apply_theme_preset(p, &mut fx),
            UiAction::CycleThemePreset => self.apply_theme_preset(self.view.theme_preset.next(), &mut fx),
            UiAction::SetAppearance(app) => self.apply_appearance(app, &mut fx),
            UiAction::SetLanguage(lang) => { self.view.language = lang; fx.language = Some(lang); }
            UiAction::OpenSettings => { self.view.settings_open = true; }
            UiAction::CloseSettings => self.view.settings_open = false,
            UiAction::Settings(act) => self.dispatch_settings_with_hooks(act, &mut fx),
            UiAction::ToggleLeftSidebar => self.view.left_sidebar_collapsed = !self.view.left_sidebar_collapsed,
            UiAction::ToggleRightSidebar => self.view.right_sidebar_collapsed = !self.view.right_sidebar_collapsed,
            UiAction::SetRightPanel(tab) => { self.view.right_panel = tab; self.view.right_sidebar_collapsed = false; }
            UiAction::Integration(act) => self.dispatch_integration(act, &mut fx),
            other => self.dispatch_extended(other, &mut fx),
        }
        self.sync_auto_bib_if_needed();
        fx
    }

    /// 分发文献变更、引文导出、阅读器与 AI 会话动作。
    fn dispatch_extended(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::RequestImportDialog => { self.record_command("files:open-dialog", "{}"); fx.file_dialog = Some(DialogRequest::OpenPapers); }
            UiAction::RequestImportFolderDialog => { self.record_command("files:pick-folder", "{}"); fx.file_dialog = Some(DialogRequest::PickFolder); }
            UiAction::QuickEnrichMetadata => self.handle_quick_enrich(fx),
            UiAction::SubmitPasteBibtex(txt) => self.handle_paste_bibtex(&txt, fx),
            UiAction::SubmitAddPaper(draft) => self.submit_add_paper_with_abstract(draft, fx),
            UiAction::CreateFolder { name, parent_id } => self.handle_create_folder(name, parent_id, fx),
            UiAction::MoveFolder { source_id, target_id, mode } => self.handle_move_folder(&source_id, target_id.as_deref(), mode, fx),
            UiAction::DeleteFolder(id) => self.handle_delete_folder(&id, fx),
            UiAction::Undo => self.handle_undo_redo(true, fx),
            UiAction::Redo => self.handle_undo_redo(false, fx),
            UiAction::TriggerSyncCheck => {
                if crate::settings_webdav::build_webdav_options(&self.settings, self.credentials.as_ref()).is_ok() {
                    if !self.view.settings.sync_running { self.spawn_run_sync(false); fx.toast = Some("已启动后台云同步…".into()); }
                } else {
                    self.view.sync_status = "本地 SQLite WAL 已同步".into();
                    fx.toast = Some(self.view.sync_status.clone());
                }
            }
            UiAction::SelectExportFormat(fmt) => self.refresh_export_preview(fmt),
            UiAction::ExecuteExport(fmt) => self.execute_export(fmt, fx),
            UiAction::CopyCitation(citekey) => self.copy_text_effect("clipboard:write-text", citekey, fx),
            UiAction::CopyFormattedCitation(pid, style) => self.copy_formatted_citation(&pid, style, fx),
            UiAction::CheckUpdates => self.run_update_check(fx),
            UiAction::LoadDemoData => self.handle_load_demo(fx),
            UiAction::OpenPaperReader(pid) => { self.open_paper_reader(&pid, fx); self.on_reader_opened(&pid); }
            UiAction::SelectTab(id) => {
                if let Some(tid) = id.as_deref()
                    && let Some(pid) = self.view.reader_tabs.iter().find(|t| t.id == tid).map(|t| t.paper_id.clone())
                {
                    self.handle_select_paper(Some(pid));
                }
                self.view.active_tab_id = id;
            }
            UiAction::CloseReaderTab(id) => self.close_reader_tab(&id),
            UiAction::ReaderPrevPage(id) => { self.step_reader_page(&id, -1); self.after_reader_page_changed(&id); }
            UiAction::ReaderNextPage(id) => { self.step_reader_page(&id, 1); self.after_reader_page_changed(&id); }
            UiAction::ReaderSearch(id, q) => self.search_in_reader(&id, &q),
            UiAction::SetPaperStatus(pid, st) => self.handle_set_status(&pid, st, fx),
            UiAction::SetPaperRating(pid, r) => self.handle_set_rating(&pid, r, fx),
            UiAction::TogglePaperFolder(pid, fid) => self.handle_toggle_folder(&pid, fid, fx),
            UiAction::AssignPaperToFolder(pid, fid) => self.handle_assign_folder(&pid, fid, fx),
            UiAction::SavePaperEdits(draft) => self.handle_save_edits(draft, fx),
            UiAction::CreateNote { paper_id, title, content } => self.handle_create_note(paper_id, title, content, fx),
            UiAction::ConfirmDeletePaper(id) => self.handle_soft_delete(&id, fx),
            UiAction::RestorePaper(id) => self.handle_restore_paper(&id, fx),
            UiAction::PurgePaper(id) => self.handle_purge_paper(&id, fx),
            UiAction::CreateAgentSession => self.create_agent_session(fx),
            UiAction::SelectAgentSession(id) => self.select_agent_session(&id),
            UiAction::SendAgentPrompt(prompt) => self.send_agent_prompt(&prompt, fx),
            UiAction::RequestAgentAttachmentDialog => { fx.open_agent_attach_dialog = true; }
            UiAction::AttachAgentPaths(paths) => self.attach_agent_paths(&paths, fx),
            UiAction::RemovePendingAgentAttachment(idx) => self.remove_pending_agent_attachment(idx),
            UiAction::CycleAgentPermissionMode => self.cycle_agent_permission(fx),
            UiAction::Agent(cmd) => self.dispatch_agent_action(cmd, fx),
            UiAction::Governance(act) => self.dispatch_governance(act, fx),
            UiAction::Reader(act) => self.dispatch_reader(act, fx),
            UiAction::ConfirmQuit => { self.housekeeping.force_quit_confirmed = true; self.lifecycle.confirm_discard(); self.view.dirty = false; self.view.close_confirm_open = false; fx.should_quit = true; }
            UiAction::CancelQuit => { self.lifecycle.cancel_close(); self.view.close_confirm_open = false; }
            other => self.dispatch_p1_or_attachment(other, fx),
        }
    }
}
