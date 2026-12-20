//! 应用状态构造器、初始视图投影与合成模式撤销/持久化辅助函数。

use crate::reader_services::{FallbackOcrEngine, UreqTranslateClient};
use crate::state::{AppState, DispatchEffects};
use crate::synthetic::build_synthetic_workspace;
use crate::tools_bridge::{init_fulltext_store, sync_agent_panel};
use litboard_agent::{PermissionMode, SessionStore};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_paper, normalize_workspace};
use litboard_platform::{
    CredentialStore, DeepLinkTarget, MemoryCredentialStore, OfflineUpdateService, UpdateStatus,
    WindowLifecycleState,
};
use litboard_search::FulltextStore;
use litboard_ui::{
    AddPaperDraft, EditPaperDraft, ExportFormat, GovernanceState, LibraryScope, LibraryStatsView,
    ResultViewMode, RightPanelTab, StatusFilter, ThemePreset, UiAppearance, UiLanguage,
    UiViewState,
};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

/// 构造空领域工作区快照。
pub(crate) fn empty_workspace() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(),
        notes: Vec::new(),
        folders: Vec::new(),
        saved_searches: Vec::new(),
        tag_colors: Default::default(),
        tag_color_records: Vec::new(),
    }
}

/// 构造默认初始视图状态投影。
pub(crate) fn default_view_state(credential_backend: &str) -> UiViewState {
    let mut expanded_folders = BTreeSet::new();
    expanded_folders.insert("f_root".to_owned());
    expanded_folders.insert("f_ui".to_owned());
    UiViewState {
        scope: LibraryScope::All, status_filter: StatusFilter::All, result_view: ResultViewMode::Papers,
        selected_folder: None, selected_tag: None, selected_year: None,
        fulltext_enabled: false, fulltext_status: String::new(),
        expanded_folders, folders: Vec::new(), tags: Vec::new(), stats: LibraryStatsView::default(),
        visible_papers: Vec::new(), entity_hits: Vec::new(), selected_paper_notes: Vec::new(),
        selected_row: None, table_sort: None, search_query: String::new(), search_focused: false,
        left_sidebar_collapsed: false, left_sidebar_width: 204.0, tags_collapsed: false,
        new_folder_open: false, new_folder_name: String::new(),
        stats_collapsed: false, chart_all_years: false, right_sidebar_collapsed: false,
        right_sidebar_width: 296.0, right_panel: RightPanelTab::Detail,
        detail_editing: false, notes_preview_mode: true, edit_draft: EditPaperDraft::default(),
        new_note_title: String::new(), new_note_content: String::new(),
        reader_tabs: Vec::new(), active_tab_id: None, agent: Default::default(),
        can_undo: false, can_redo: false, sync_status: "本地 WAL 就绪".into(),
        detail_drawer_open: false, settings_open: false, add_dialog_open: false, add_draft: AddPaperDraft::default(),
        cite_dialog_open: false, citation_previews: Vec::new(),
        export_dialog_open: false, export_format: ExportFormat::Bibtex, export_preview: String::new(),
        paste_dialog_open: false, paste_bibtex_text: String::new(),
        search_help_open: false, bridge_dialog_open: false, close_confirm_open: false,
        theme_preset: ThemePreset::AcademicSlate, appearance: UiAppearance::Light, language: UiLanguage::ZhCn,
        credential_backend: credential_backend.to_owned(), update_status_text: "v0.2.0-rust".to_owned(),
        status_banner: None, gov: GovernanceState::default(), dirty: false,
    }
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
        let mut state = Self::new_inner(Some(svc), empty_workspace(), fulltext, agent_store, credentials, view);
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
        let mut state = Self::new_inner(None, ws, fulltext, agent_store, credentials, view);
        state.rebuild_projection();
        state
    }

    /// 组装内部字段的统一构造器。
    fn new_inner(
        library: Option<WorkspaceService>,
        memory_ws: WorkspaceSnapshot,
        fulltext: Option<FulltextStore>,
        agent_store: SessionStore,
        credentials: MemoryCredentialStore,
        view: UiViewState,
    ) -> Self {
        Self {
            library, memory_ws, memory_undo: Vec::new(), memory_redo: Vec::new(),
            fulltext, agent_store, permission_mode: PermissionMode::Auto,
            pending_agent_files: Vec::new(), open_docs: HashMap::new(),
            translate_client: Arc::new(UreqTranslateClient::default()),
            ocr_engine: Arc::new(FallbackOcrEngine),
            ocr_cancel_token: None,
            view, lifecycle: WindowLifecycleState::default(), credentials,
            update_service: OfflineUpdateService, update_status: UpdateStatus::Idle,
            next_request_seq: 1, command_log: Vec::new(),
        }
    }

    /// 应用策展主题预设并同步外观标志。
    pub(crate) fn apply_theme_preset(&mut self, preset: ThemePreset, fx: &mut DispatchEffects) {
        self.view.theme_preset = preset;
        self.view.appearance = if preset.is_dark() { UiAppearance::Dark } else { UiAppearance::Light };
        fx.theme_preset = Some(preset);
    }

    /// 应用亮暗外观并切换对应学术亮色或 Mocha 暗色预设。
    pub(crate) fn apply_appearance(&mut self, app: UiAppearance, fx: &mut DispatchEffects) {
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
        self.view.search_query.clear();
        self.view.status_filter = StatusFilter::All;
        self.view.selected_folder = None;
        self.view.selected_tag = None;
        self.view.selected_year = None;
        self.view.fulltext_enabled = false;
        self.view.fulltext_status.clear();
        self.rebuild_projection();
    }

    /// 将文献更新写入真实库或内存快照并刷新视图。
    pub(crate) fn upsert_paper_and_persist(&mut self, paper: PaperSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_paper(paper);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.papers.iter_mut().find(|p| p.id == paper.id) {
                *slot = paper;
            } else {
                self.memory_ws.papers.push(paper);
            }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
    }

    /// 离线规范化补全缺失字段并返回更新篇数。
    pub(crate) fn enrich_missing_fields_offline(&mut self) -> usize {
        let list: Vec<PaperSnapshot> = self
            .workspace_ref()
            .papers
            .iter()
            .filter(|p| p.deleted_at.is_none())
            .cloned()
            .collect();
        let mut updated = 0usize;
        for mut p in list {
            let before = p.clone();
            normalize_paper(&mut p);
            if p != before {
                self.upsert_paper_and_persist(p);
                updated += 1;
            }
        }
        updated
    }

    /// 合成模式压入撤销快照。
    pub(crate) fn push_memory_undo(&mut self) {
        self.memory_undo.push(self.memory_ws.clone());
        self.memory_redo.clear();
        self.sync_undo_flags(!self.memory_undo.is_empty(), false);
    }

    /// 合成模式执行撤销或重做。
    pub(crate) fn apply_memory_undo_redo(&mut self, is_undo: bool) -> bool {
        let next = if is_undo {
            let prev = self.memory_undo.pop();
            if prev.is_some() {
                self.memory_redo.push(self.memory_ws.clone());
            }
            prev
        } else {
            let redo = self.memory_redo.pop();
            if redo.is_some() {
                self.memory_undo.push(self.memory_ws.clone());
            }
            redo
        };
        if let Some(ws) = next {
            self.memory_ws = ws;
            self.sync_undo_flags(!self.memory_undo.is_empty(), !self.memory_redo.is_empty());
            true
        } else {
            false
        }
    }

    /// 同步顶栏撤销/重做按钮可用态。
    pub(crate) fn sync_undo_flags(&mut self, can_undo: bool, can_redo: bool) {
        self.view.can_undo = can_undo;
        self.view.can_redo = can_redo;
    }

    /// 标记合成工作区脏状态（供退出确认守卫检测）。
    pub(crate) fn mark_memory_dirty(&mut self) {
        self.lifecycle.dirty = true;
        self.view.dirty = true;
    }

    /// 应用收到的 `litboard://` 深链并选中对应文献。
    pub fn apply_deep_link(&mut self, target: &DeepLinkTarget) {
        match target {
            DeepLinkTarget::Paper { paper_id, page, .. } => {
                self.view.scope = LibraryScope::All;
                self.clear_filters();
                if let Some(pos) = self.view.visible_papers.iter().position(|p| &p.id == paper_id) {
                    self.view.selected_row = Some(pos);
                    self.view.detail_drawer_open = true;
                    self.sync_selected_paper_extras();
                }
                self.view.status_banner = Some(format!("深链定位：{} (第 {} 页)", paper_id.as_str(), page));
            }
            DeepLinkTarget::AgentOutput { output_url } => {
                self.view.status_banner = Some(format!("输出链接：{output_url}"));
            }
        }
    }
}
