//! `litboard-app` 应用组合根状态、后端服务编排与动作分发总线。
#[path = "state_demo.rs"]
mod state_demo;
#[path = "reader_pdf_reading.rs"]
mod reader_pdf_reading;
#[path = "state_dispatch.rs"]
mod state_dispatch;
#[path = "note_drafts.rs"]
mod note_drafts;
use crate::agent_runtime::AgentBridge;
use crate::app_settings::AppSettings;
use crate::attachment_ops::{NativeOsLauncher, OsAttachmentLauncher};
use crate::auto_housekeeping::HousekeepingState;
use crate::cred_vault::ProtectedFileCredentialStore;
use crate::legacy_electron_cfg::migrate;
use crate::live_dispatch::IntegrationRuntime;
use crate::reader_note_export::ExternalOpenHook;
use crate::reader_services::{FallbackOcrEngine, SavedReadPos, TranslateClient, UreqTranslateClient};
use crate::research_bridge::init_research_db;
use crate::settings_dispatch::SettingsRuntime;
use crate::state_init::{default_view_state, empty_workspace};
use crate::tools_bridge::{LoadedReaderDoc, init_fulltext_store};
use crate::zotero_cloud_job::ZoteroCloudJobRuntime;
use litboard_agent::{PermissionMode, SessionStore};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_ocr::{OcrCancelToken, OcrEngine};
use litboard_platform::{
    ClipboardAction, CredentialStore, DialogRequest, UpdateStatus, WindowLifecycleState,
};
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_research::SharedResearchDb;
use litboard_search::SharedFulltextStore;
use litboard_types::RequestId;
use litboard_ui::{ThemePreset, UiAppearance, UiLanguage, UiViewState};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
/// 单次分发产生的平台与界面副作用。
#[derive(Debug, Default)]
pub struct DispatchEffects {
    #[doc = "需要应用的策展主题预设。"] pub theme_preset: Option<ThemePreset>,
    #[doc = "需要应用的外观模式变更。"] pub appearance: Option<UiAppearance>,
    #[doc = "需要应用的语言标签变更。"] pub language: Option<UiLanguage>,
    #[doc = "需要写入系统剪贴板的文本。"] pub clipboard: Option<ClipboardAction>,
    #[doc = "需要弹出的原生文件对话框。"] pub file_dialog: Option<DialogRequest>,
    #[doc = "需要打开 AI 多模态附件选择框（图片/txt/md/pdf）。"] pub open_agent_attach_dialog: bool,
    #[doc = "需要调整界面字体缩放百分比（85–150）。"] pub font_scale_pct: Option<u16>,
    #[doc = "需要打开设置中心目录/文件选择对话框（键名）。"] pub settings_file_dialog: Option<String>,
    #[doc = "需要打开 Word 的自定义 CSL 样式文件选择框。"] pub open_csl_dialog: bool,
    #[doc = "需要为指定入口打开 CSL 样式文件选择框。"] pub csl_dialog_target: Option<litboard_ui::integration_state::CslTarget>,
    #[doc = "需要选择 Word 源文件或副本路径。"] pub word_file_dialog: Option<crate::live_word::WordFileDialog>,
    #[doc = "需要打开离线引文网络 HTML 快照保存框。"] pub open_graph_export_dialog: bool,
    #[doc = "选择主 PDF 导出文件夹。"] pub open_pdf_export_dialog: bool,
    #[doc = "需要打开可刷新引文 Word `.docx` 保存框。"] pub open_docx_export_dialog: bool,
    #[doc = "需要为指定文献弹出本地多附件选择框。"] pub attach_files_for_paper: Option<litboard_types::PaperId>,
    #[doc = "需要打开阅读笔记 Word `.docx` 保存框（标签 ID）。"] pub open_note_docx_tab_id: Option<String>,
    #[doc = "需要展示的轻提示文案。"] pub toast: Option<String>,
    #[doc = "是否确认退出应用。"] pub should_quit: bool,
}

/// 组合根持有的完整应用状态（支持真实 SQLite `WorkspaceService` 或内存合成工作区）。
pub struct AppState {
    #[doc = "真实 SQLite 文献库服务。"] pub(crate) library: Option<WorkspaceService>,
    #[doc = "已读取且待明确确认的 JSON 备份恢复计划。"] pub(crate) pending_json_restore: Option<crate::actions_library::json_restore::PendingJsonRestore>,
    #[doc = "已打开的导入选择器及冻结的目标，空字符串是根目录。"] pub(crate) pending_folder_import_target: Option<String>,
    #[doc = "合成模式下的内存领域快照。"] pub(crate) memory_ws: WorkspaceSnapshot,
    #[doc = "合成模式撤销栈。"] pub(crate) memory_undo: Vec<WorkspaceSnapshot>,
    #[doc = "合成模式重做栈。"] pub(crate) memory_redo: Vec<WorkspaceSnapshot>,
    pub(crate) memory_history_group: bool,
    #[doc = "全文检索引擎（线程安全共享）。"] pub(crate) fulltext: Option<Arc<SharedFulltextStore>>,
    #[doc = "调研库句柄（`research.db`，供 AI 调研发现与纯 Rust 引文图视图共享）。"] pub research_db: Option<Arc<SharedResearchDb>>,
    #[doc = "本地配置目录（含 `settings.json`）。"] pub(crate) config_dir: Option<PathBuf>,
    #[doc = "本地文献库目录（供下载 OA PDF 附件落盘）。"] pub(crate) library_dir: Option<PathBuf>,
    #[doc = "自动维护与退出守卫状态。"] pub(crate) housekeeping: HousekeepingState,
    #[doc = "AI 会话磁盘存储（`litboard-agent`）。"] pub(crate) agent_store: SessionStore,
    #[doc = "后台非阻塞流式 Agent 运行时桥接器。"] pub(crate) agent_bridge: AgentBridge,
    #[doc = "当前 AI 权限模式。"] pub(crate) permission_mode: PermissionMode,
    #[doc = "待随下一条 AI 消息发送的多模态本地附件路径。"] pub(crate) pending_agent_files: Vec<std::path::PathBuf>,
    #[doc = "已打开的 PDF/EPUB 阅读器句柄表。"] pub(crate) open_docs: HashMap<String, LoadedReaderDoc>,
    #[doc = "按标签隔离的后台渲染任务。"] pub(crate) pdf_jobs: HashMap<String, crate::tools_bridge::reader_render::PdfJob>,
    #[doc = "按标签隔离的 PDF 内嵌批注扫描。"] pub(crate) embedded_scans: HashMap<String, crate::reader_ops::embedded::EmbeddedScan>,
    #[doc = "EPUB 独立朗读控制器（Windows SAPI）。"] pub(crate) epub_tts: crate::epub_ops::EpubTtsController,
    #[doc = "内存模式阅读进度回退表（`readpos:<paper_id>`）。"] pub(crate) memory_readpos: HashMap<String, SavedReadPos>,
    pub(crate) pdf_reading: reader_pdf_reading::PdfReadingClock,
    pub(crate) reader_translation_config: Option<(String, String)>,
    #[doc = "PDF 保存框打开时冻结的导出目标。"] pub(crate) pending_pdf_export: Option<crate::reader_note_export::PdfExport>,
    #[doc = "可注入的外部打开文件钩子（无头测试替身）。"] pub(crate) external_open_hook: Option<ExternalOpenHook>,
    #[doc = "可注入的纯 Rust 划词翻译客户端。"] pub(crate) translate_client: Arc<dyn TranslateClient>,
    #[doc = "可注入的 OCR 引擎（用于 `litboard-ocr` 批次识别）。"] pub(crate) ocr_engine: Arc<dyn OcrEngine>,
    #[doc = "当前活跃 OCR 任务的协作取消令牌。"] pub(crate) ocr_cancel_token: Option<OcrCancelToken>,
    #[doc = "可注入的外部程序打开与文件管理器定位启动器。"] pub(crate) os_launcher: Arc<dyn OsAttachmentLauncher>,
    #[doc = "外部集成运行时（浏览器扩展桥、Word 写作、在线补全与引文图）。"] pub(crate) integrations: IntegrationRuntime,
    #[doc = "Zotero 云端 PDF 后台迁移运行时。"] pub(crate) zotero_cloud: ZoteroCloudJobRuntime,
    #[doc = "投射给 `litboard-ui` 的纯视图状态。"] pub view: UiViewState,
    pub(crate) projection_generation: u64,
    #[doc = "持久化应用设置（4 大分组）。"] pub settings: AppSettings,
    #[doc = "设置中心运行时与云同步计划缓存。"] pub(crate) settings_rt: SettingsRuntime,
    #[doc = "窗口生命周期状态机。"] pub lifecycle: WindowLifecycleState,
    #[doc = "凭据存储后端。"] pub credentials: Box<dyn CredentialStore>,
    #[doc = "当前更新状态。"] pub update_status: UpdateStatus,
    #[doc = "递增序号。"] pub(crate) next_request_seq: u64,
    #[doc = "已分发命令历史。"] pub command_log: Vec<CommandEnvelope>,
    _demo_root: Option<tempfile::TempDir>,
}

impl AppState {
    /// 打开真实本地配置目录与 SQLite 文献库目录初始化应用状态。
    pub fn open_library(config_dir: &Path, library_dir: &Path) -> Result<Self, String> {
        Self::open_library_with_bootstrap(config_dir, library_dir, None)
    }

    /// 恢复文献库并迁移旧版设置。
    pub fn open_library_with_bootstrap(config_dir: &Path, library_dir: &Path, bootstrap_dir: Option<&Path>) -> Result<Self, String> {
        let svc = crate::data_bootstrap::open_bootstrapped_library(config_dir, library_dir, bootstrap_dir)?;
        Self::from_open_library(config_dir, library_dir, bootstrap_dir, svc)
    }

    /// 基于已核验的库初始化运行状态。
    pub(crate) fn from_open_library(config_dir: &Path, library_dir: &Path, bootstrap_dir: Option<&Path>,
        svc: litboard_library::WorkspaceService) -> Result<Self, String> {
        let catalog = crate::research_bridge::open_catalog(config_dir, library_dir);
        let credentials: Box<dyn CredentialStore> = Box::new(ProtectedFileCredentialStore::open(config_dir));
        let mut temporary = None;
        let migration = migrate(config_dir, library_dir, bootstrap_dir, credentials.as_ref(), &mut temporary);
        let view = default_view_state(credentials.backend_name());
        let rt = SettingsRuntime::new(config_dir.to_path_buf(), library_dir.to_path_buf());
        let mut state = Self::new_inner(
            Some(svc), empty_workspace(), None, catalog.as_ref().ok().cloned(), Some(config_dir.to_path_buf()),
            Some(library_dir.to_path_buf()), SessionStore::at_workspace_root(config_dir), credentials, view, rt,
            IntegrationRuntime::new(Some(config_dir), Some(library_dir)),
        );
        state.housekeeping.bootstrap_dir = bootstrap_dir.map(Path::to_path_buf);
        state.ocr_engine = crate::ocr_ort_bridge::create_default_ocr_engine(config_dir);
        state.hydrate_settings(temporary, migration.as_ref().err());
        state.sync_csl_choices();
        state.restore_word_doc_style();
        state.refresh_agent_panel(None);
        state.rebuild_projection();
        if let Err(err) = migration {
            state.view.status_banner = Some(format!("旧版设置迁移失败：{err}"));
        }
        if let Err(err) = catalog {
            state.view.status_banner = Some(format!("调研库不可用，文献库可继续使用。{err}"));
        }
        state.run_startup_housekeeping();
        state.refresh_attachment_local_flags();
        Ok(state)
    }

    /// 组装应用初始状态。
    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        library: Option<WorkspaceService>, memory_ws: WorkspaceSnapshot, fulltext: Option<Arc<SharedFulltextStore>>,
        research_db: Option<Arc<SharedResearchDb>>, config_dir: Option<PathBuf>, library_dir: Option<PathBuf>,
        agent_store: SessionStore, credentials: Box<dyn CredentialStore>, view: UiViewState,
        settings_rt: SettingsRuntime, integrations: IntegrationRuntime,
    ) -> Self {
        Self {
            library, pending_json_restore: None, pending_folder_import_target: None,
            memory_ws, memory_undo: Vec::new(), memory_redo: Vec::new(),
            memory_history_group: false,
            fulltext, research_db, config_dir, library_dir, housekeeping: HousekeepingState::default(),
            agent_store, agent_bridge: AgentBridge::default(), permission_mode: PermissionMode::Auto,
            pending_agent_files: Vec::new(), open_docs: HashMap::new(), pdf_jobs: HashMap::new(), embedded_scans: HashMap::new(),
            projection_generation: 0,
            epub_tts: crate::epub_ops::EpubTtsController::new(Arc::new(crate::epub_ops::WindowsSapiTtsBackend::new())),
            memory_readpos: HashMap::new(), pdf_reading: reader_pdf_reading::PdfReadingClock::default(),
            reader_translation_config: None, external_open_hook: None, pending_pdf_export: None,
            translate_client: Arc::new(UreqTranslateClient::default()), ocr_engine: Arc::new(FallbackOcrEngine),
            ocr_cancel_token: None, os_launcher: Arc::new(NativeOsLauncher), integrations,
            zotero_cloud: ZoteroCloudJobRuntime::default(),
            view, settings: AppSettings::default(), settings_rt,
            lifecycle: WindowLifecycleState::default(), credentials,
            update_status: UpdateStatus::Idle, next_request_seq: 1, command_log: Vec::new(),
            _demo_root: None,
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

    /// 记录协议命令信封，超出容量时裁剪最旧记录防止内存无限增长。
    pub(crate) fn record_command(&mut self, channel: &str, payload: &str) {
        const MAX_COMMAND_LOG: usize = 1024;
        if self.command_log.len() >= MAX_COMMAND_LOG {
            let drop_count = self.command_log.len() - (MAX_COMMAND_LOG / 2) + 1;
            self.command_log.drain(..drop_count);
        }
        let seq = self.next_seq();
        let req_id = RequestId::new(format!("req_{seq}")).expect("req id");
        self.command_log.push(CommandEnvelope::new(req_id, channel, JsonPayload::new(payload)));
    }

}
