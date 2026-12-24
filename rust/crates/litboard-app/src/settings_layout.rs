//! 持久化工作区布局，按稳定字段保存列设置。

use super::AppSettings;
use crate::legacy_browser_storage::LegacyUiPreferences;
use crate::state::AppState;
use litboard_ui::state::table_preferences::{ColumnLayout, KEYS};
use litboard_ui::{DETAIL_SECTION_KEYS, UiViewState};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 只保存用户布局偏好。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LayoutPreferences {
    left_width: u16,
    right_width: u16,
    left_collapsed: bool,
    right_collapsed: bool,
    stats_collapsed: bool,
    expanded_folders: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_detail_sections")]
    collapsed_detail_sections: Option<BTreeSet<String>>,
    column_widths: BTreeMap<String, u16>,
    hidden_columns: BTreeSet<String>,
    extra_columns: BTreeSet<String>,
}

impl Default for LayoutPreferences {
    /// 沿用新工作区初始尺寸和列布局。
    fn default() -> Self {
        Self { left_width: 228, right_width: 336, left_collapsed: false, right_collapsed: false,
            stats_collapsed: false, expanded_folders: Some(["f_root".into(), "f_ui".into()].into()),
            collapsed_detail_sections: None, column_widths: BTreeMap::new(),
            hidden_columns: BTreeSet::new(), extra_columns: BTreeSet::new() }
    }
}

impl LayoutPreferences {
    /// 恢复工作区新旧布局。
    pub(crate) fn restore(&self, view: &mut UiViewState) {
        view.left_sidebar_width = f32::from(self.left_width.clamp(100, 360));
        view.right_sidebar_width = f32::from(self.right_width.clamp(100, 800));
        view.left_sidebar_collapsed = self.left_collapsed;
        view.right_sidebar_collapsed = self.right_collapsed;
        view.stats_collapsed = self.stats_collapsed;
        if let Some(ids) = &self.expanded_folders { view.expanded_folders.clone_from(ids); }
        if let Some(sections) = &self.collapsed_detail_sections {
            view.collapsed_detail_sections.clone_from(sections);
        }
        view.column_layout = ColumnLayout { widths: self.column_widths.clone(), hidden: self.hidden_columns.clone() };
        view.column_layout.normalize();
        let shown = |i: usize| self.extra_columns.contains(KEYS[i]);
        view.set_extra_columns((shown(8), shown(9), shown(10), shown(11)));
    }

    /// 比较布局并避免每帧复制目录树。
    pub(crate) fn changed(&self, view: &UiViewState) -> bool {
        let extra = view.extra_columns();
        let flags = [extra.0, extra.1, extra.2, extra.3];
        self.left_width != view.left_sidebar_width.round() as u16
            || self.right_width != view.right_sidebar_width.round() as u16
            || self.left_collapsed != view.left_sidebar_collapsed
            || self.right_collapsed != view.right_sidebar_collapsed
            || self.stats_collapsed != view.stats_collapsed
            || self.expanded_folders.as_ref() != Some(&view.expanded_folders)
            || self.detail_sections_changed(view)
            || self.column_widths != view.column_layout.widths
            || self.hidden_columns != view.column_layout.hidden
            || KEYS[8..].iter().zip(flags).any(|(&key, show)| self.extra_columns.contains(key) != show)
    }

    /// 从视图提取所有布局字段。
    pub(crate) fn capture(view: &UiViewState) -> Self {
        let extra = view.extra_columns();
        let flags = [extra.0, extra.1, extra.2, extra.3];
        Self {
            left_width: view.left_sidebar_width.round() as u16,
            right_width: view.right_sidebar_width.round() as u16,
            left_collapsed: view.left_sidebar_collapsed, right_collapsed: view.right_sidebar_collapsed,
            stats_collapsed: view.stats_collapsed, expanded_folders: Some(view.expanded_folders.clone()),
            collapsed_detail_sections: Some(valid_detail_sections(view.collapsed_detail_sections.clone())),
            column_widths: view.column_layout.widths.clone(), hidden_columns: view.column_layout.hidden.clone(),
            extra_columns: KEYS[8..].iter().zip(flags).filter(|(_, flag)| *flag).map(|(&key, _)| key.to_owned()).collect(),
        }
    }

    /// 优先使用即时保存的主窗口折叠状态。
    pub(crate) fn prefer_saved_detail_sections(&mut self, settings: &Self) {
        if let Some(sections) = &settings.collapsed_detail_sections {
            self.collapsed_detail_sections = Some(sections.clone());
        }
    }

    /// 旧布局缺少字段时等同于全部展开。
    fn detail_sections_changed(&self, view: &UiViewState) -> bool {
        self.collapsed_detail_sections.as_ref().map_or_else(
            || !view.collapsed_detail_sections.is_empty(),
            |sections| sections != &view.collapsed_detail_sections,
        )
    }

    /// 合并可信浏览器的面板与表格偏好。
    pub(crate) fn import(&mut self, prefs: &LegacyUiPreferences) {
        if let Some(value) = prefs.left_pane_width { self.left_width = value; }
        if let Some(value) = prefs.right_pane_width { self.right_width = value; }
        if let Some(value) = prefs.left_sidebar_collapsed { self.left_collapsed = value; }
        if let Some(value) = prefs.right_sidebar_collapsed { self.right_collapsed = value; }
        for (&key, col) in &prefs.table_columns {
            if let Some(width) = col.width { self.column_widths.insert(key.to_owned(), width); }
            if col.visible == Some(false) && KEYS[2..8].contains(&key) { self.hidden_columns.insert(key.to_owned()); }
            if col.visible == Some(true) && KEYS[8..].contains(&key) { self.extra_columns.insert(key.to_owned()); }
        }
    }
}

/// 判断是否为持久化的详情分组。
fn is_detail_section(key: &str) -> bool {
    DETAIL_SECTION_KEYS.contains(&key)
}

/// 过滤未知或废弃的详情分组键。
fn valid_detail_sections(mut sections: BTreeSet<String>) -> BTreeSet<String> {
    sections.retain(|key| is_detail_section(key));
    sections
}

/// 读取并校验已保存的折叠分组。
fn deserialize_detail_sections<'de, D: Deserializer<'de>>(value: D) -> Result<Option<BTreeSet<String>>, D::Error> {
    Ok(Option::<BTreeSet<String>>::deserialize(value)?.map(valid_detail_sections))
}

impl AppState {
    /// 切换当前窗一个有效分组的折叠状态。
    pub(crate) fn toggle_detail_section(&mut self, key: String) {
        if is_detail_section(&key) && !self.view.collapsed_detail_sections.remove(&key) {
            self.view.collapsed_detail_sections.insert(key);
        }
    }
}

impl AppSettings {
    /// 保存当前布局，同时保留其他设置。
    pub(crate) fn capture_layout(&mut self, view: &UiViewState) {
        self.layout = LayoutPreferences::capture(view);
    }
}
