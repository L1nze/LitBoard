//! 应用状态构造器、初始视图投影与合成模式撤销/持久化辅助函数。

#[path = "save_feedback.rs"]
mod save_feedback;

use crate::governance_extra_ops::project_saved_searches;
use crate::governance_scan::{project_all_active_refs, project_selected_related};
use crate::projection::{
    FilterParams, build_entity_hits, compute_stats, filter_and_sort_papers, project_folders,
    project_paper_notes, project_tags,
};
use crate::reader_services::project_annotations_for_paper;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::build_citation_previews;
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_paper, normalize_workspace};
use litboard_platform::DeepLinkTarget;
use litboard_search::FulltextSearchOptions;
use litboard_types::PaperId;
use litboard_ui::{
    AddPaperDraft, EditPaperDraft, ExportFormat, GovernanceState, LibraryScope, LibraryStatsView,
    ResultViewMode, RightPanelTab, SettingsViewState, StatusFilter, SyncDialogsState, ThemePreset,
    UiAppearance, UiLanguage, UiViewState,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// 构造空领域工作区快照。
pub(crate) fn empty_workspace() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(), notes: Vec::new(), folders: Vec::new(),
        saved_searches: Vec::new(), tag_colors: Default::default(), tag_color_records: Vec::new(),
    }
}

/// 构造默认初始视图状态投影。
pub(crate) fn default_view_state(credential_backend: &str) -> UiViewState {
    let expanded_folders = ["f_root".to_owned(), "f_ui".to_owned()].into_iter().collect();
    UiViewState {
        scope: LibraryScope::All, status_filter: StatusFilter::All, result_view: ResultViewMode::Papers,
        selected_folder: None, selected_tag: None, selected_year: None, fulltext_enabled: false, fulltext_status: String::new(),
        expanded_folders, expanded_paper_ids: BTreeSet::new(), annotation_tags: BTreeMap::new(), annotation_pages: BTreeMap::new(),
        reader_workbench: Default::default(), folders: Vec::new(), tags: Vec::new(), stats: LibraryStatsView::default(),
        visible_papers: Vec::new(), entity_hits: Vec::new(), selected_paper_notes: Vec::new(), selected_row: None, table_sort: None,
        search_query: String::new(), search_focused: false, left_sidebar_collapsed: false, left_sidebar_width: 228.0,
        tags_collapsed: false, new_folder_open: false, new_folder_name: String::new(), stats_collapsed: false, chart_all_years: false,
        right_sidebar_collapsed: false, right_sidebar_width: 336.0, right_panel: RightPanelTab::Detail,
        detail_editing: false, notes_preview_mode: true, edit_draft: EditPaperDraft::default(),
        new_note_title: String::new(), new_note_content: String::new(), reader_tabs: Vec::new(), active_tab_id: None,
        agent: Default::default(), graph_view: Default::default(), can_undo: false, can_redo: false,
        sync_status: "本地 WAL 就绪".into(), detail_drawer_open: false, settings_open: false, add_dialog_open: false,
        add_draft: AddPaperDraft::default(), cite_dialog_open: false, citation_previews: Vec::new(), export_dialog_open: false,
        export_format: ExportFormat::Bibtex, export_preview: String::new(), paste_dialog_open: false, paste_bibtex_text: String::new(),
        search_help_open: false, bridge_dialog_open: false, close_confirm_open: false, theme_preset: ThemePreset::LinearLight,
        appearance: UiAppearance::Light, language: UiLanguage::ZhCn, credential_backend: credential_backend.to_owned(),
        app_version: format!("v{}", crate::live_update::APP_CURRENT_VERSION),
        update_status_text: format!("v{}", crate::live_update::APP_CURRENT_VERSION), status_banner: None, dirty: false,
        settings: SettingsViewState::default(), sync_dialogs: SyncDialogsState::default(),
        integrations: Default::default(), gov: GovernanceState::default(),
    }
}

impl AppState {
    /// 首帧复用设置中心的外观和语言应用逻辑。
    pub(crate) fn startup_effects(&self) -> DispatchEffects {
        let view = &self.view;
        let auto = view.settings.theme_id == "auto";
        DispatchEffects { theme_preset: (!auto).then_some(view.theme_preset), language: Some(view.language),
            appearance: auto.then_some(UiAppearance::System), font_scale_pct: Some(view.settings.font_scale_pct), ..Default::default() }
    }
    /// 保存文献并向调用者报告提交状态。
    pub(crate) fn upsert_paper_and_persist(&mut self, paper: PaperSnapshot) -> bool {
        if let Some(svc) = &mut self.library {
            svc.upsert_paper(paper);
            let saved = self.retry_library_save().is_ok();
            self.rebuild_projection();
            return saved;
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
        true
    }

    /// 离线规范化并统计已成功保存的文献。
    pub(crate) fn enrich_missing_fields_offline(&mut self) -> usize {
        let list: Vec<_> = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).cloned().collect();
        let mut updated = 0usize;
        for mut p in list {
            let before = p.clone();
            normalize_paper(&mut p);
            if p != before {
                if !self.upsert_paper_and_persist(p) { break; }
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

    /// 处理选中行变更并刷新右侧笔记、引文预览与当前行本机附件存在标记。
    pub(crate) fn handle_select_paper(&mut self, id: Option<PaperId>) {
        self.record_command("ui:select-paper", &format!("{id:?}"));
        let prev = self.view.selected_paper().map(|p| p.id.clone());
        if let Some(pid) = id
            && let Some(pos) = self.view.visible_papers.iter().position(|p| p.id == pid)
        {
            self.view.selected_row = Some(pos);
        }
        if self.view.selected_paper().map(|p| &p.id) != prev.as_ref() {
            self.view.detail_editing = false;
        }
        self.sync_selected_paper_extras();
        self.refresh_attachment_local_flags();
    }

    /// 按全部筛选条件、全文检索、排序条件重建 UI 投影。
    pub fn rebuild_projection(&mut self) {
        let selected_id = self.view.selected_paper().map(|p| p.id.clone());
        let ft_pages = self.compute_fulltext_hits();
        let (rows, folders, tags, stats, hits, saved, all_refs) = {
            let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
            let params = FilterParams {
                scope: self.view.scope, status: self.view.status_filter, folder: self.view.selected_folder.as_deref(),
                tag: self.view.selected_tag.as_deref(), year: self.view.selected_year, query: &self.view.search_query,
                fulltext_pages: ft_pages.as_ref(), sort: self.view.table_sort,
            };
            (
                filter_and_sort_papers(ws, &params), project_folders(&ws.folders, &ws.papers), project_tags(ws), compute_stats(ws),
                build_entity_hits(ws, self.view.result_view, &self.view.search_query), project_saved_searches(ws), project_all_active_refs(ws),
            )
        };
        (self.view.folders, self.view.tags, self.view.stats, self.view.entity_hits) = (folders, tags, stats, hits);
        (self.view.gov.saved_searches, self.view.gov.all_active_refs) = (saved, all_refs);
        self.view.selected_row = selected_id.and_then(|id| rows.iter().position(|p| p.id == id)).or_else(|| (!rows.is_empty()).then_some(0));
        self.view.visible_papers = rows;
        let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
        for tab in &mut self.view.reader_tabs { tab.annotations = project_annotations_for_paper(ws, &tab.paper_id); }
        self.sync_annotation_meta_maps();
        self.sync_selected_paper_extras();
        self.refresh_attachment_local_flags();
        self.sync_integrations_projection();
    }

    /// 全文检索开启时按需加载索引并查询每篇文献命中的 1 基页码集合。
    pub(crate) fn compute_fulltext_hits(&mut self) -> Option<HashMap<String, Vec<usize>>> {
        if !self.view.fulltext_enabled { self.view.fulltext_status.clear(); return None; }
        if self.view.search_query.trim().is_empty() {
            self.view.fulltext_status = "请输入正文关键词".into();
            return Some(HashMap::new());
        }
        self.ensure_fulltext_loaded();
        let Some(store) = &self.fulltext else {
            self.view.fulltext_status = "全文索引未就绪".into();
            return Some(HashMap::new());
        };
        let query = self.view.search_query.clone();
        let (pages_map, status) = store.with_store(|s| match s.search(&query, FulltextSearchOptions::default()) {
            Ok(res) => {
                let mut map: HashMap<String, BTreeSet<usize>> = HashMap::new();
                for hit in res.hits {
                    let entry = map.entry(hit.paper_id).or_default();
                    for p0 in hit.pages { entry.insert(p0 + 1); }
                }
                let out: HashMap<String, Vec<usize>> = map.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect();
                let st = format!("全文命中 {} 篇", out.len());
                (out, st)
            }
            Err(_) => (HashMap::new(), "全文索引未就绪".into()),
        });
        self.view.fulltext_status = status;
        Some(pages_map)
    }

    /// 刷新当前选中文献关联的独立笔记、相关文献互链与四类引文预览（O(1) 无全库扫描）。
    pub(crate) fn sync_selected_paper_extras(&mut self) {
        let selected_id = self.view.selected_paper().map(|p| p.id.clone());
        let (notes, cites, related) = {
            let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
            let related = project_selected_related(ws, selected_id.as_ref());
            let (notes, cites) = match selected_id.as_ref() {
                Some(pid) => (
                    project_paper_notes(ws, pid.as_str()),
                    ws.papers.iter().find(|p| &p.id == pid).map(build_citation_previews).unwrap_or_default(),
                ),
                None => (Vec::new(), Vec::new()),
            };
            (notes, cites, related)
        };
        (self.view.selected_paper_notes, self.view.citation_previews, self.view.gov.selected_related) = (notes, cites, related);
    }

    /// 仅探测当前选中文献的附件本机存在标记（O(1) 磁盘调用，消除点选行批量 stat 卡顿）。
    pub(crate) fn refresh_attachment_local_flags(&mut self) {
        if self.library.is_none() { return; }
        if let Some(idx) = self.view.selected_row && let Some(row) = self.view.visible_papers.get_mut(idx) {
            for att in &mut row.attachments {
                att.is_local = !att.path.is_empty() && std::path::Path::new(&att.path).exists();
            }
        }
    }

    /// 应用策展主题预设并同步外观标志。
    pub(crate) fn apply_theme_preset(&mut self, preset: ThemePreset, fx: &mut DispatchEffects) {
        self.view.theme_preset = preset;
        self.view.appearance = if preset.is_dark() { UiAppearance::Dark } else { UiAppearance::Light };
        fx.theme_preset = Some(preset);
    }

    /// 应用亮暗外观并切换对应 Linear 浅白或 Cursor 曜石暗预设。
    pub(crate) fn apply_appearance(&mut self, app: UiAppearance, fx: &mut DispatchEffects) {
        self.view.appearance = app;
        let preset = match app {
            UiAppearance::Dark => ThemePreset::ObsidianDark,
            UiAppearance::Light => ThemePreset::LinearLight,
            UiAppearance::System => self.view.theme_preset,
        };
        self.view.theme_preset = preset;
        fx.appearance = Some(app);
        fx.theme_preset = Some(preset);
    }
}
