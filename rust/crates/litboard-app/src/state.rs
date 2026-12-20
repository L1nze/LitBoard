//! `litboard-app` 应用组合根状态、后端服务编排与动作分发总线。

use crate::live_dispatch::IntegrationRuntime;
use crate::projection::{
    FilterParams, build_entity_hits, compute_stats, filter_and_sort_papers, project_folders,
    project_paper_notes, project_tags,
};
use crate::state_init::{default_view_state, empty_workspace};
use crate::synthetic::build_synthetic_workspace;
use crate::tools_bridge::{
    LoadedReaderDoc, build_citation_previews, init_fulltext_store, run_fulltext_search,
    sync_agent_panel,
};
use litboard_agent::{PermissionMode, SessionStore};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_platform::{
    ClipboardAction, CredentialStore, DialogRequest, MemoryCredentialStore,
    OfflineUpdateService, UpdateStatus, WindowLifecycleState,
};
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_search::FulltextStore;
use litboard_types::{PaperId, RequestId};
use litboard_ui::{
    StatusFilter, ThemePreset, UiAction, UiAppearance, UiLanguage, UiViewState,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// 单次分发产生的平台与界面副作用。
#[derive(Debug, Default)]
pub struct DispatchEffects {
    #[doc = "需要应用的策展主题预设。"] pub theme_preset: Option<ThemePreset>,
    #[doc = "需要应用的外观模式变更。"] pub appearance: Option<UiAppearance>,
    #[doc = "需要应用的语言标签变更。"] pub language: Option<UiLanguage>,
    #[doc = "需要写入系统剪贴板的文本。"] pub clipboard: Option<ClipboardAction>,
    #[doc = "需要弹出的原生文件对话框。"] pub file_dialog: Option<DialogRequest>,
    #[doc = "需要打开 AI 多模态附件选择框（图片/txt/md/pdf）。"] pub open_agent_attach_dialog: bool,
    #[doc = "需要打开自定义 CSL 样式文件选择框。"] pub open_csl_dialog: bool,
    #[doc = "需要打开离线引文网络 HTML 快照保存框。"] pub open_graph_export_dialog: bool,
    #[doc = "需要展示的轻提示文案。"] pub toast: Option<String>,
    #[doc = "是否确认退出应用。"] pub should_quit: bool,
}

/// 组合根持有的完整应用状态（支持真实 SQLite `WorkspaceService` 或内存合成工作区）。
pub struct AppState {
    #[doc = "真实 SQLite 文献库服务。"] pub(crate) library: Option<WorkspaceService>,
    #[doc = "合成模式下的内存领域快照。"] pub(crate) memory_ws: WorkspaceSnapshot,
    #[doc = "合成模式撤销栈。"] pub(crate) memory_undo: Vec<WorkspaceSnapshot>,
    #[doc = "合成模式重做栈。"] pub(crate) memory_redo: Vec<WorkspaceSnapshot>,
    #[doc = "全文检索引擎（`litboard-search`）。"] fulltext: Option<FulltextStore>,
    #[doc = "AI 会话磁盘存储（`litboard-agent`）。"] pub(crate) agent_store: SessionStore,
    #[doc = "当前 AI 权限模式。"] pub(crate) permission_mode: PermissionMode,
    #[doc = "待随下一条 AI 消息发送的多模态本地附件路径。"] pub(crate) pending_agent_files: Vec<std::path::PathBuf>,
    #[doc = "已打开的 PDF/EPUB 阅读器句柄表。"] pub(crate) open_docs: HashMap<String, LoadedReaderDoc>,
    #[doc = "外部集成运行时（浏览器扩展桥、Word 写作、在线补全与引文图）。"] pub(crate) integrations: IntegrationRuntime,
    #[doc = "投射给 `litboard-ui` 的纯视图状态。"] pub view: UiViewState,
    #[doc = "窗口生命周期状态机。"] pub lifecycle: WindowLifecycleState,
    #[doc = "凭据存储后端。"] pub credentials: MemoryCredentialStore,
    #[doc = "更新检查服务。"] pub(crate) update_service: OfflineUpdateService,
    #[doc = "当前更新状态。"] pub update_status: UpdateStatus,
    #[doc = "递增序号。"] next_request_seq: u64,
    #[doc = "已分发命令历史。"] pub command_log: Vec<CommandEnvelope>,
}

impl AppState {
    /// 打开真实本地配置目录与 SQLite 文献库目录初始化应用状态。
    pub fn open_library(config_dir: &Path, library_dir: &Path) -> Result<Self, String> {
        let svc = WorkspaceService::open(config_dir, library_dir).map_err(|e| e.to_string())?;
        let fulltext = init_fulltext_store(Some(library_dir), svc.workspace());
        let agent_store = SessionStore::at_workspace_root(config_dir);
        let credentials = MemoryCredentialStore::new();
        let mut view = default_view_state(credentials.backend_name());
        view.agent = sync_agent_panel(&agent_store, PermissionMode::Auto, None);
        let integrations = IntegrationRuntime::new(Some(config_dir), Some(library_dir));
        let mut state = Self::new_inner(Some(svc), empty_workspace(), fulltext, agent_store, credentials, view, integrations);
        state.rebuild_projection();
        Ok(state)
    }

    /// 使用指定数量合成文献初始化应用状态（50k 大库基准跳过全文本建索引以保毫秒级启动）。
    pub fn with_synthetic_count(count: usize) -> Self {
        let credentials = MemoryCredentialStore::new();
        let ws = build_synthetic_workspace(count);
        let fulltext = (count <= 500).then(|| init_fulltext_store(None, &ws)).flatten();
        let agent_root = std::env::temp_dir().join(format!("litboard-agent-demo-{}", std::process::id()));
        let agent_store = SessionStore::at_workspace_root(&agent_root);
        let mut view = default_view_state(credentials.backend_name());
        if count <= 500 {
            view.agent = sync_agent_panel(&agent_store, PermissionMode::Auto, None);
        }
        let integrations = IntegrationRuntime::new(None, None);
        let mut state = Self::new_inner(None, ws, fulltext, agent_store, credentials, view, integrations);
        state.rebuild_projection();
        state
    }

    /// 组装内部字段的统一构造器。
    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        library: Option<WorkspaceService>,
        memory_ws: WorkspaceSnapshot,
        fulltext: Option<FulltextStore>,
        agent_store: SessionStore,
        credentials: MemoryCredentialStore,
        view: UiViewState,
        integrations: IntegrationRuntime,
    ) -> Self {
        Self {
            library, memory_ws, memory_undo: Vec::new(), memory_redo: Vec::new(),
            fulltext, agent_store, permission_mode: PermissionMode::Auto,
            pending_agent_files: Vec::new(), open_docs: HashMap::new(), integrations,
            view, lifecycle: WindowLifecycleState::default(), credentials,
            update_service: OfflineUpdateService, update_status: UpdateStatus::Idle,
            next_request_seq: 1, command_log: Vec::new(),
        }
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
            UiAction::SelectScope(s) => { self.view.scope = s; self.view.selected_folder = None; self.rebuild_projection(); }
            UiAction::SetStatusFilter(s) => { self.view.status_filter = s; self.rebuild_projection(); }
            UiAction::SetResultView(v) => { self.view.result_view = v; self.rebuild_projection(); }
            UiAction::SelectFolder(f) => { self.view.selected_folder = f; self.rebuild_projection(); }
            UiAction::ToggleTagFilter(t) => { self.view.selected_tag = (self.view.selected_tag.as_deref() != Some(t.as_str())).then_some(t); self.rebuild_projection(); }
            UiAction::ToggleYearFilter(y) => { self.view.selected_year = (self.view.selected_year != Some(y)).then_some(y); self.rebuild_projection(); }
            UiAction::ClearAllFilters => self.clear_filters(),
            UiAction::ToggleFulltextSearch => { self.view.fulltext_enabled = !self.view.fulltext_enabled; self.rebuild_projection(); }
            UiAction::SelectPaper(id) => self.handle_select_paper(id),
            UiAction::ToggleDetailDrawer(open) => self.view.detail_drawer_open = open,
            UiAction::SearchChanged(q) => { self.view.search_query = q; self.rebuild_projection(); }
            UiAction::SetThemePreset(p) => self.apply_theme_preset(p, &mut fx),
            UiAction::CycleThemePreset => self.apply_theme_preset(self.view.theme_preset.next(), &mut fx),
            UiAction::SetAppearance(app) => self.apply_appearance(app, &mut fx),
            UiAction::SetLanguage(lang) => { self.view.language = lang; fx.language = Some(lang); }
            UiAction::OpenSettings => self.view.settings_open = true,
            UiAction::CloseSettings => self.view.settings_open = false,
            UiAction::ToggleLeftSidebar => self.view.left_sidebar_collapsed = !self.view.left_sidebar_collapsed,
            UiAction::ToggleRightSidebar => self.view.right_sidebar_collapsed = !self.view.right_sidebar_collapsed,
            UiAction::SetRightPanel(tab) => { self.view.right_panel = tab; self.view.right_sidebar_collapsed = false; }
            UiAction::Integration(act) => self.dispatch_integration(act, &mut fx),
            other => self.dispatch_extended(other, &mut fx),
        }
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
            UiAction::Undo => self.handle_undo_redo(true, fx),
            UiAction::Redo => self.handle_undo_redo(false, fx),
            UiAction::TriggerSyncCheck => { self.view.sync_status = "本地 SQLite WAL 已同步".into(); fx.toast = Some(self.view.sync_status.clone()); }
            UiAction::SelectExportFormat(fmt) => self.refresh_export_preview(fmt),
            UiAction::ExecuteExport(fmt) => self.execute_export(fmt, fx),
            UiAction::CopyCitation(citekey) => self.copy_text_effect("clipboard:write-text", citekey, fx),
            UiAction::CopyFormattedCitation(pid, style) => self.copy_formatted_citation(&pid, style, fx),
            UiAction::CheckUpdates => self.run_update_check(fx),
            UiAction::LoadDemoData => self.handle_load_demo(fx),
            UiAction::OpenPaperReader(pid) => self.open_paper_reader(&pid, fx),
            UiAction::SelectTab(id) => self.view.active_tab_id = id,
            UiAction::CloseReaderTab(id) => self.close_reader_tab(&id),
            UiAction::ReaderPrevPage(id) => self.step_reader_page(&id, -1),
            UiAction::ReaderNextPage(id) => self.step_reader_page(&id, 1),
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
            UiAction::ConfirmQuit => { self.lifecycle.confirm_discard(); self.view.dirty = false; self.view.close_confirm_open = false; fx.should_quit = true; }
            UiAction::CancelQuit => { self.lifecycle.cancel_close(); self.view.close_confirm_open = false; }
            _ => {}
        }
    }

    /// 应用策展主题预设并同步外观标志。
    fn apply_theme_preset(&mut self, preset: ThemePreset, fx: &mut DispatchEffects) {
        self.view.theme_preset = preset;
        self.view.appearance = if preset.is_dark() { UiAppearance::Dark } else { UiAppearance::Light };
        fx.theme_preset = Some(preset);
    }

    /// 应用亮暗外观并切换对应学术亮色或 Mocha 暗色预设。
    fn apply_appearance(&mut self, app: UiAppearance, fx: &mut DispatchEffects) {
        self.view.appearance = app;
        let preset = match app {
            UiAppearance::Dark => ThemePreset::CatppuccinMocha,
            UiAppearance::Light => ThemePreset::AcademicSlate,
            UiAppearance::System => self.view.theme_preset,
        };
        self.view.theme_preset = preset;
        fx.appearance = Some(app);
        fx.theme_preset = Some(preset);
    }

    /// 清除所有激活筛选并刷新视图。
    pub(crate) fn clear_filters(&mut self) {
        self.view.search_query.clear(); self.view.status_filter = StatusFilter::All;
        self.view.selected_folder = None; self.view.selected_tag = None; self.view.selected_year = None;
        self.view.fulltext_enabled = false; self.view.fulltext_status.clear();
        self.rebuild_projection();
    }

    /// 处理选中行变更并刷新右侧笔记与引文预览。
    fn handle_select_paper(&mut self, id: Option<PaperId>) {
        self.record_command("ui:select-paper", &format!("{id:?}"));
        if let Some(pid) = id && let Some(pos) = self.view.visible_papers.iter().position(|p| p.id == pid) {
            self.view.selected_row = Some(pos);
        }
        self.sync_selected_paper_extras();
    }

    /// 按全部筛选条件、全文检索、排序条件重建 UI 投影并同步桥接缓存。
    pub fn rebuild_projection(&mut self) {
        let selected_id = self.view.selected_paper().map(|p| p.id.clone());
        let ft_ids = self.compute_fulltext_ids();
        let (rows, folders, tags, stats, hits) = {
            let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
            let params = FilterParams {
                scope: self.view.scope, status: self.view.status_filter,
                folder: self.view.selected_folder.as_deref(), tag: self.view.selected_tag.as_deref(),
                year: self.view.selected_year, query: &self.view.search_query,
                fulltext_ids: ft_ids.as_ref(), sort: self.view.table_sort,
            };
            (filter_and_sort_papers(ws, &params), project_folders(&ws.folders, &ws.papers), project_tags(ws), compute_stats(ws), build_entity_hits(ws, self.view.result_view, &self.view.search_query))
        };
        self.view.folders = folders; self.view.tags = tags; self.view.stats = stats; self.view.entity_hits = hits;
        self.view.selected_row = selected_id.and_then(|id| rows.iter().position(|p| p.id == id)).or_else(|| (!rows.is_empty()).then_some(0));
        self.view.visible_papers = rows;
        self.sync_selected_paper_extras();
        self.sync_integrations_projection();
    }

    /// 全文检索开启时调用 `FulltextStore` 查询命中 ID 集合。
    fn compute_fulltext_ids(&mut self) -> Option<HashSet<String>> {
        if !self.view.fulltext_enabled { self.view.fulltext_status.clear(); return None; }
        let Some(store) = &self.fulltext else { self.view.fulltext_status = "全文索引未就绪".into(); return Some(HashSet::new()); };
        let (ids, status) = run_fulltext_search(store, &self.view.search_query);
        self.view.fulltext_status = status;
        Some(ids)
    }

    /// 刷新当前选中文献关联的独立笔记与四类引文预览。
    pub(crate) fn sync_selected_paper_extras(&mut self) {
        let Some(pid) = self.view.selected_paper().map(|p| p.id.clone()) else {
            self.view.selected_paper_notes.clear(); self.view.citation_previews.clear(); return;
        };
        let (notes, cites) = {
            let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
            (project_paper_notes(ws, pid.as_str()), ws.papers.iter().find(|p| p.id == pid).map(build_citation_previews).unwrap_or_default())
        };
        self.view.selected_paper_notes = notes;
        self.view.citation_previews = cites;
    }
}
