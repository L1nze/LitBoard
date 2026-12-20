//! `litboard-app` 应用状态、命令总线与过滤排序投影。

use crate::projection::{project_from_service, project_paper_row};
use crate::synthetic::{build_synthetic_folders, build_synthetic_papers};
use cpui::Sort;
use litboard_library::WorkspaceService;
use litboard_platform::{
    ClipboardAction, CredentialStore, DeepLinkTarget, DialogRequest, MemoryCredentialStore,
    OfflineUpdateService, UpdateService, UpdateStatus, WindowLifecycleState,
};
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_types::{PaperId, RequestId};
use litboard_ui::{LibraryScope, PaperRowView, UiAction, UiAppearance, UiLanguage, UiViewState};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// 单次分发产生的平台与界面副作用。
#[derive(Debug, Default)]
pub struct DispatchEffects {
    /// 需要应用的外观模式变更。
    pub appearance: Option<UiAppearance>,
    /// 需要应用的语言标签变更。
    pub language: Option<UiLanguage>,
    /// 需要写入系统剪贴板的文本。
    pub clipboard: Option<ClipboardAction>,
    /// 需要弹出的原生文件对话框。
    pub file_dialog: Option<DialogRequest>,
    /// 需要展示的轻提示文案。
    pub toast: Option<String>,
    /// 是否确认退出应用。
    pub should_quit: bool,
}

/// 组合根持有的完整应用状态（支持合成演示模式或真实 SQLite `WorkspaceService`）。
pub struct AppState {
    /// 可选真实文献库服务（阶段 2 起用于正式读写持久化）。
    library: Option<WorkspaceService>,
    /// 内存全量文献投影行。
    all_papers: Vec<PaperRowView>,
    /// 投射给 `litboard-ui` 的纯视图状态。
    pub view: UiViewState,
    /// 窗口生命周期状态机。
    pub lifecycle: WindowLifecycleState,
    /// 凭据存储后端。
    pub credentials: MemoryCredentialStore,
    /// 更新检查服务。
    update_service: OfflineUpdateService,
    /// 当前更新状态。
    pub update_status: UpdateStatus,
    /// 递增命令序号。
    next_request_seq: u64,
    /// 已分发命令历史（供烟测与审计核对）。
    pub command_log: Vec<CommandEnvelope>,
}

impl AppState {
    /// 打开真实本地配置目录与 SQLite 文献库目录初始化应用状态。
    pub fn open_library(config_dir: &Path, library_dir: &Path) -> Result<Self, String> {
        let svc = WorkspaceService::open(config_dir, library_dir).map_err(|e| e.to_string())?;
        let (all_papers, folders) = project_from_service(&svc);
        let credentials = MemoryCredentialStore::new();
        let mut view = default_view_state(all_papers.len(), credentials.backend_name());
        view.folders = folders;
        view.update_status_text = "v0.1.0-stage2".to_owned();
        let mut state = Self {
            library: Some(svc), all_papers, view, lifecycle: WindowLifecycleState::default(),
            credentials, update_service: OfflineUpdateService, update_status: UpdateStatus::Idle,
            next_request_seq: 1, command_log: Vec::new(),
        };
        state.rebuild_projection();
        Ok(state)
    }

    /// 使用指定数量合成文献初始化应用状态。
    pub fn with_synthetic_count(count: usize) -> Self {
        let credentials = MemoryCredentialStore::new();
        let view = default_view_state(count, credentials.backend_name());
        let mut state = Self {
            library: None,
            all_papers: build_synthetic_papers(count),
            view,
            lifecycle: WindowLifecycleState::default(),
            credentials,
            update_service: OfflineUpdateService,
            update_status: UpdateStatus::Idle,
            next_request_seq: 1,
            command_log: Vec::new(),
        };
        state.rebuild_projection();
        state
    }

    /// 记录协议命令信封，保持与阶段 0 契约贯通。
    fn record_command(&mut self, channel: &str, payload: &str) {
        let req_id = RequestId::new(format!("req_{}", self.next_request_seq)).expect("req id");
        self.next_request_seq += 1;
        self.command_log.push(CommandEnvelope::new(req_id, channel, JsonPayload::new(payload)));
    }

    /// 消费单条界面动作并更新应用状态与副作用。
    pub fn dispatch(&mut self, action: UiAction) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        match action {
            UiAction::SelectScope(scope) => { self.view.scope = scope; self.rebuild_projection(); }
            UiAction::SelectFolder(folder) => { self.view.selected_folder = folder; self.rebuild_projection(); }
            UiAction::SelectPaper(id) => self.record_command("ui:select-paper", &format!("{id:?}")),
            UiAction::ToggleDetailDrawer(open) => self.view.detail_drawer_open = open,
            UiAction::SearchChanged(q) => { self.view.search_query = q; self.rebuild_projection(); }
            UiAction::SetAppearance(app) => { self.view.appearance = app; fx.appearance = Some(app); }
            UiAction::SetLanguage(lang) => { self.view.language = lang; fx.language = Some(lang); }
            UiAction::OpenSettings => self.view.settings_open = true,
            UiAction::CloseSettings => self.view.settings_open = false,
            other => self.dispatch_platform_or_mutation(other, &mut fx),
        }
        fx
    }

    /// 处理涉及平台对话框、剪贴板、更新、删除与退出确认的动作。
    fn dispatch_platform_or_mutation(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::RequestImportDialog => {
                self.record_command("files:open-dialog", "{}");
                fx.file_dialog = Some(DialogRequest::OpenPapers);
            }
            UiAction::CopyCitation(citekey) => {
                self.record_command("clipboard:write-text", &citekey);
                fx.clipboard = Some(ClipboardAction::CopyText(citekey.clone()));
                fx.toast = Some(format!("Copied: {citekey}"));
            }
            UiAction::CheckUpdates => self.run_update_check(fx),
            UiAction::ConfirmDeletePaper(id) => self.delete_paper(&id, fx),
            UiAction::ConfirmQuit => {
                self.lifecycle.confirm_discard();
                self.view.dirty = false;
                self.view.close_confirm_open = false;
                fx.should_quit = true;
            }
            UiAction::CancelQuit => {
                self.lifecycle.cancel_close();
                self.view.close_confirm_open = false;
            }
            _ => {}
        }
    }

    /// 执行更新检查并刷新界面展示文本。
    fn run_update_check(&mut self, fx: &mut DispatchEffects) {
        self.record_command("update:check", "{}");
        self.update_status = self.update_service.check_now("0.1.0-stage1");
        self.view.update_status_text = match &self.update_status {
            UpdateStatus::UpToDate { current_version } => format!("Up to date ({current_version})"),
            UpdateStatus::Available { version, .. } => format!("Update available: {version}"),
            UpdateStatus::Error(err) => format!("Error: {err}"),
            UpdateStatus::Checking => "Checking...".into(),
            UpdateStatus::Idle => "Idle".into(),
        };
        fx.toast = Some(self.view.update_status_text.clone());
    }

    /// 删除文献：真实库模式走软删除并增量落盘，合成模式标脏供退出保护测试。
    fn delete_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        self.record_command("library:delete-paper", id.as_str());
        if let Some(svc) = &mut self.library {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as i64);
            svc.soft_delete_paper(id.as_str(), now);
            let _ = svc.save_incremental();
            let (papers, folders) = project_from_service(svc);
            self.all_papers = papers;
            self.view.folders = folders;
        } else {
            self.all_papers.retain(|p| &p.id != id);
            self.lifecycle.dirty = true;
            self.view.dirty = true;
        }
        self.rebuild_projection();
        fx.toast = Some(format!("Deleted {}", id.as_str()));
    }

    /// 应用收到的 `litboard://` 深链并选中对应文献。
    pub fn apply_deep_link(&mut self, target: &DeepLinkTarget) {
        match target {
            DeepLinkTarget::Paper { paper_id, page, .. } => {
                self.view.scope = LibraryScope::All;
                self.view.selected_folder = None;
                self.view.search_query.clear();
                self.rebuild_projection();
                if let Some(pos) = self.view.visible_papers.iter().position(|p| &p.id == paper_id) {
                    self.view.selected_row = Some(pos);
                    self.view.detail_drawer_open = true;
                }
                self.view.status_banner = Some(format!("Deep link: {} (page {})", paper_id.as_str(), page));
            }
            DeepLinkTarget::AgentOutput { output_url } => {
                self.view.status_banner = Some(format!("Output link: {output_url}"));
            }
        }
    }

    /// 按范围、目录、查询 AST / 搜索词与排序条件重建可见文献列表。
    pub fn rebuild_projection(&mut self) {
        let query = self.view.search_query.trim();
        let selected_id = self.view.selected_paper().map(|p| p.id.clone());
        let base_rows: Vec<PaperRowView> = if let Some(svc) = &self.library && !query.is_empty() {
            svc.search(query).into_iter().map(project_paper_row).collect()
        } else {
            let q_lower = query.to_lowercase();
            self.all_papers.iter().filter(|p| matches_query(p, &q_lower)).cloned().collect()
        };
        let mut rows: Vec<PaperRowView> = base_rows
            .into_iter()
            .filter(|p| matches_scope(p, self.view.scope))
            .filter(|p| self.view.selected_folder.as_ref().is_none_or(|f| p.folder_ids.contains(f)))
            .collect();
        if let Some(sort) = self.view.table_sort {
            apply_sort(&mut rows, sort);
        }
        self.view.selected_row = selected_id
            .and_then(|id| rows.iter().position(|p| p.id == id))
            .or_else(|| (!rows.is_empty()).then_some(0));
        self.view.visible_papers = rows;
    }
}

/// 构造默认初始视图状态投影。
fn default_view_state(count: usize, credential_backend: &str) -> UiViewState {
    let mut expanded_folders = BTreeSet::new();
    expanded_folders.insert("f_root".to_owned());
    expanded_folders.insert("f_ui".to_owned());
    UiViewState {
        scope: LibraryScope::All, selected_folder: None, expanded_folders,
        folders: build_synthetic_folders(count), visible_papers: Vec::new(),
        selected_row: (count > 0).then_some(0), table_sort: None, search_query: String::new(),
        search_focused: false, detail_drawer_open: false, settings_open: false, close_confirm_open: false,
        appearance: UiAppearance::Light, language: UiLanguage::ZhCn,
        credential_backend: credential_backend.to_owned(),
        update_status_text: "v0.1.0-stage1".to_owned(), status_banner: None, dirty: false,
    }
}

/// 判断文献是否满足当前左侧范围筛选。
fn matches_scope(paper: &PaperRowView, scope: LibraryScope) -> bool {
    match scope {
        LibraryScope::All => true,
        LibraryScope::Unread => paper.status == "unread",
        LibraryScope::Reading => paper.status == "reading",
    }
}

/// 判断文献是否命中搜索词。
fn matches_query(paper: &PaperRowView, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    paper.title.to_lowercase().contains(query)
        || paper.authors.to_lowercase().contains(query)
        || paper.venue.to_lowercase().contains(query)
        || paper.tags.iter().any(|t| t.to_lowercase().contains(query))
}

/// 按 CPUI 表格排序配置对可见文献行排序。
fn apply_sort(rows: &mut [PaperRowView], sort: Sort) {
    rows.sort_by(|a, b| {
        let ord = match sort.column {
            0 => a.title.cmp(&b.title),
            1 => a.authors.cmp(&b.authors),
            2 => a.year.cmp(&b.year),
            3 => a.venue.cmp(&b.venue),
            _ => a.id.cmp(&b.id),
        };
        sort.order(ord)
    });
}
