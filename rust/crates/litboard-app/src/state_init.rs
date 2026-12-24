//! 应用状态构造器、初始视图投影与合成模式撤销/持久化辅助函数。

#[path = "state_attachment_flags.rs"]
mod attachment_flags;

#[path = "save_feedback.rs"]
mod save_feedback;

use crate::app_settings::{appearance_for_theme_id, preset_from_theme_id};
use crate::governance_extra_ops::project_saved_searches;
use crate::governance_scan::{project_all_active_refs, project_selected_related};
use crate::projection::{
    FilterParams, compute_stats, project_results, project_folders,
    project_paper_notes, project_tags,
};
use crate::reader_services::project_annotations_for_paper;
use crate::state::{AppState, DispatchEffects};
use litboard_library::WorkspaceService;
use litboard_model::{WorkspaceSnapshot, normalize_paper};
use litboard_platform::DeepLinkTarget;
#[path = "projection_fulltext.rs"]
mod fulltext;
use litboard_types::PaperId;
use litboard_ui::{StatusFilter, ThemePreset, UiAppearance, UiViewState};
use std::collections::{BTreeMap, HashMap};

/// 构造空领域工作区快照。
pub(crate) fn empty_workspace() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(), notes: Vec::new(), folders: Vec::new(),
        saved_searches: Vec::new(), tag_colors: Default::default(), tag_color_records: Vec::new(),
    }
}

/// 构造默认初始视图状态投影。
pub(crate) fn default_view_state(credential_backend: &str) -> UiViewState {
    let mut view = UiViewState {
        left_sidebar_width: 228.0,
        right_sidebar_width: 336.0,
        notes_preview_mode: true,
        sync_status: "本地 WAL 就绪".into(),
        appearance: UiAppearance::Light,
        theme_preset: ThemePreset::DEFAULT_LIGHT,
        credential_backend: credential_backend.to_owned(),
        app_version: format!("v{}", crate::live_update::APP_CURRENT_VERSION),
        update_status_text: format!("v{}", crate::live_update::APP_CURRENT_VERSION),
        ..Default::default()
    };
    let id = view.workspace.add_library();
    view.mount_library(Some(id));
    view.expanded_folders = ["f_root".to_owned(), "f_ui".to_owned()].into_iter().collect();
    view
}

/// 生成去重并按大小写无关顺序排列的活动引用键。
fn bibkey_choices(ws: &WorkspaceSnapshot) -> Vec<String> {
    let mut keys = BTreeMap::new();
    for paper in ws.papers.iter().filter(|paper| paper.deleted_at.is_none()) {
        let key = paper.key.trim();
        if !key.is_empty() { keys.entry(key.to_lowercase()).or_insert_with(|| key.to_owned()); }
    }
    keys.into_values().collect()
}

impl AppState {
    /// 首帧复用设置中心的外观和语言应用逻辑。
    pub(crate) fn startup_effects(&self) -> DispatchEffects {
        let view = &self.view;
        let theme_id = &view.settings.theme_id;
        let appearance = appearance_for_theme_id(theme_id);
        let preset = (appearance != UiAppearance::System).then(|| preset_from_theme_id(theme_id));
        DispatchEffects { theme_preset: preset, language: Some(view.language), appearance: Some(appearance),
            font_scale_pct: Some(view.settings.font_scale_pct), ..Default::default() }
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
        if self.memory_history_group { return; }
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

    /// 定位系统文献深链，文件需在应用内点击。
    pub fn apply_deep_link(&mut self, target: &DeepLinkTarget) {
        let mut fx = DispatchEffects::default();
        match target {
            DeepLinkTarget::Paper { .. } => self.open_source_link(target, &mut fx),
            DeepLinkTarget::AgentOutput { .. } => {
                fx.toast = Some("请在 LitBoard 内点击已登记的文件链接".into());
            }
        }
        self.view.status_banner = fx.toast;
    }

    /// 清除所有激活筛选并刷新视图。
    pub(crate) fn clear_filters(&mut self) {
        self.reset_filters();
        self.rebuild_projection();
    }

    /// 清理查询和筛选条件，允许一次性设置新范围。
    pub(crate) fn reset_filters(&mut self) {
        self.view.search_query.clear();
        self.view.exact_bibkeys.clear();
        self.view.search_sort_override = false;
        self.view.status_filter = StatusFilter::All;
        self.clear_folder_selection();
        self.clear_paper_selection();
        self.view.selected_tag = None;
        self.view.selected_year = None;
        self.view.fulltext_enabled = false;
        self.view.fulltext_status.clear();
    }

    /// 处理选中行变更并刷新右侧笔记、引文预览与当前行本机附件存在标记。
    pub(crate) fn handle_select_paper(&mut self, id: Option<PaperId>) {
        self.view.folder_has_focus = false;
        self.record_command("ui:select-paper", &format!("{id:?}"));
        let prev = self.view.library_selected_paper().map(|p| p.id.clone());
        if let Some(pid) = id
            && let Some(pos) = self.view.visible_papers.iter().position(|p| p.id == pid)
        {
            self.view.selected_row = Some(pos);
        }
        if self.view.library_selected_paper().map(|p| &p.id) != prev.as_ref() {
            self.view.detail_editing = false;
        }
        self.sync_selected_paper_extras();
        self.refresh_attachment_local_flags();
    }

    /// 按全部筛选条件、全文检索、排序条件重建 UI 投影。
    pub fn rebuild_projection(&mut self) {
        self.projection_generation = self.projection_generation.wrapping_add(1);
        self.refresh_projection_without_generation();
    }

    /// 刷新窗口投影，保持共享库版本。
    pub(crate) fn refresh_projection_without_generation(&mut self) {
        self.view.invalidate_other_libraries();
        self.rebuild_library_rows();
        let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
        let (folders, tags, stats) = (project_folders(&ws.folders, &ws.papers), project_tags(ws), compute_stats(ws));
        let (saved, refs, keys) = (project_saved_searches(ws), project_all_active_refs(ws), bibkey_choices(ws));
        (self.view.folders, self.view.tags, self.view.stats) = (folders, tags, stats);
        (self.view.gov.saved_searches, self.view.gov.all_active_refs, self.view.gov.bibkey_choices) = (saved, refs, keys);
        self.refresh_projection_details();
        self.refresh_workspace_notes();
    }

    /// 按当前库标签条件重建检索结果。
    pub(crate) fn rebuild_library_rows(&mut self) {
        self.reconcile_folder_selection();
        let selected_id = self.view.library_selected_id.take()
            .or_else(|| self.view.library_selected_paper().map(|p| p.id.clone()));
        let ft_pages = self.compute_fulltext_hits();
        let ws = self.workspace_ref();
        let folder_ids = crate::folder_ops::selected_folder_descendants(&ws.folders, &self.view.selected_folders);
        let params = FilterParams {
            scope: self.view.scope, status: self.view.status_filter, folder: self.view.selected_folder.as_deref(),
            folder_ids: &folder_ids, tag: self.view.selected_tag.as_deref(), year: self.view.selected_year,
            query: &self.view.search_query, exact_bibkeys: &self.view.exact_bibkeys, fulltext_pages: ft_pages.as_ref(),
            sort: self.view.table_sort, search_sort_override: self.view.search_sort_override,
        };
        let (rows, hits, error) = project_results(ws, &params, self.view.result_view);
        self.view.selected_row = selected_id.and_then(|id| rows.iter().position(|p| p.id == id))
            .or_else(|| (!self.view.library_allow_empty_selection && !rows.is_empty()).then_some(0));
        self.view.visible_papers = rows;
        self.view.entity_hits = hits;
        self.view.search_error = error;
        self.view.library_stale = false;
        self.sync_search_relevance_order();
        self.refresh_view_attachment_flags();
    }

    /// 更新当前库标签和选中文献详情。
    pub(crate) fn rebuild_focused_library(&mut self) {
        self.rebuild_library_rows();
        self.sync_selected_paper_extras();
    }

    /// 同步表头当前是否显示排序方向。
    fn sync_search_relevance_order(&mut self) {
        let query = self.view.search_query.trim();
        self.view.search_relevance_order = !self.view.search_sort_override && !query.is_empty()
            && self.view.exact_bibkeys.is_empty()
            && (self.view.fulltext_enabled || litboard_query::plain_terms(query).is_some());
    }

    /// 刷新阅读标签、详情和集成视图。
    fn refresh_projection_details(&mut self) {
        let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
        for tab in &mut self.view.reader_tabs { tab.annotations = project_annotations_for_paper(ws, &tab.paper_id); }
        self.sync_annotation_meta_maps();
        self.sync_reader_paper();
        self.sync_selected_paper_extras();
        self.refresh_view_attachment_flags();
        self.sync_integrations_projection();
    }

    /// 全文检索开启时按需加载索引并查询每篇文献命中的 1 基页码集合。
    pub(crate) fn compute_fulltext_hits(&mut self) -> Option<HashMap<String, litboard_search::FulltextHit>> {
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
        let (pages_map, status) = store.with_store(|s| fulltext::search(s, self.workspace_ref(), &self.view.search_query));
        self.view.fulltext_status = status;
        Some(pages_map)
    }

    /// 刷新选中文献的笔记、互链和引文预览。
    pub(crate) fn sync_selected_paper_extras(&mut self) {
        let selected_id = self.view.selected_paper().map(|p| p.id.clone());
        let focused_id = self.view.focused_paper().map(|p| p.id.clone());
        let (notes, related) = {
            let ws = self.library.as_ref().map_or(&self.memory_ws, WorkspaceService::workspace);
            let notes = selected_id.as_ref().map_or_else(Vec::new, |id| project_paper_notes(ws, id.as_str()));
            (notes, project_selected_related(ws, focused_id.as_ref()))
        };
        (self.view.selected_paper_notes, self.view.gov.selected_related) = (notes, related);
        self.sync_focused_primary_note();
        self.refresh_citation_preview();
        self.refresh_note_editors();
    }

    /// 应用策展主题预设并同步外观标志。
    pub(crate) fn apply_theme_preset(&mut self, preset: ThemePreset, fx: &mut DispatchEffects) {
        self.dispatch_integ_prefs_action(litboard_ui::SettingsAction::SelectThemeId(preset.theme_id().into()), fx);
    }

    /// 按明暗外观切换主题。
    pub(crate) fn apply_appearance(&mut self, app: UiAppearance, fx: &mut DispatchEffects) {
        let id = match app {
            UiAppearance::Dark => ThemePreset::ObsidianDark.theme_id(),
            UiAppearance::Light => ThemePreset::DEFAULT_LIGHT.theme_id(),
            UiAppearance::System => "auto",
        };
        self.dispatch_integ_prefs_action(litboard_ui::SettingsAction::SelectThemeId(id.into()), fx);
    }
}
