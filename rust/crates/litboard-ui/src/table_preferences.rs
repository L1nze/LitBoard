//! 用固定字段保存文献表宽度和显隐，避免动态下标错位。

use super::{ExtraTableColumn, UiViewState, table_sort};
use std::collections::{BTreeMap, BTreeSet};

/// 文献表列顺序与旧版字段名一致。
pub const KEYS: [&str; 12] = ["attachment", "title", "status", "authors", "year", "venue", "rank", "rating", "tags", "addedAt", "updatedAt", "doi"];

/// 文献表内可保存的列设置。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ColumnLayout {
    /// 按字段保存的逻辑像素宽度。
    pub widths: BTreeMap<String, u16>,
    /// 隐藏的普通元数据列。
    pub hidden: BTreeSet<String>,
}

impl ColumnLayout {
    /// 保留固定列并筛除未知字段。
    pub fn normalize(&mut self) {
        self.hidden.retain(|key| KEYS[2..8].contains(&key.as_str()));
        self.widths.retain(|key, width| {
            if !KEYS.contains(&key.as_str()) || *width == 0 { return false; }
            *width = (*width).clamp(if key == "title" { 180 } else { 48 }, 800);
            true
        });
    }

    /// 判断普通列是否可见。
    pub fn shown(&self, index: usize) -> bool {
        !self.hidden.contains(KEYS[index])
    }

    /// 按固定字段取出可见列的宽度。
    pub(crate) fn visible_keys(&self, extras: (bool, bool, bool, bool)) -> Vec<&'static str> {
        let basic = (0..8).filter(|&index| self.shown(index)).map(|i| KEYS[i]);
        basic.chain(table_sort::visible_extra_columns(extras).map(|c| KEYS[c as usize])).collect()
    }

    /// 应用拖动及双击还原后的宽度。
    pub(crate) fn update_widths(&mut self, keys: &[&str], widths: &[f32]) {
        for (&key, &width) in keys.iter().zip(widths) {
            if width > 0.0 {
                let value = (width.round() as u16).clamp(if key == "title" { 180 } else { 48 }, 800);
                if self.widths.get(key) != Some(&value) { self.widths.insert(key.to_owned(), value); }
            } else { self.widths.remove(key); }
        }
    }
}

impl UiViewState {
    /// 获取扩展列开关。
    pub fn extra_columns(&self) -> (bool, bool, bool, bool) {
        (self.gov.show_col_tags, self.gov.show_col_added, self.gov.show_col_updated, self.gov.show_col_doi)
    }

    /// 设置扩展列开关。
    pub fn set_extra_columns(&mut self, flags: (bool, bool, bool, bool)) {
        (self.gov.show_col_tags, self.gov.show_col_added, self.gov.show_col_updated, self.gov.show_col_doi) = flags;
    }

    /// 恢复所有列的默认宽度和显隐。
    pub fn reset_table_columns(&mut self) {
        self.column_layout = ColumnLayout::default();
        self.set_extra_columns(Default::default());
    }
}

/// 将扩展列标识转换成持久化字段。
pub fn extra_key(column: ExtraTableColumn) -> &'static str { KEYS[column as usize] }

#[cfg(test)]
mod tests {
    use super::*;

    /// 隐藏前列后仍按原字段保存宽度。
    #[test]
    fn resize_after_hiding_columns() {
        let mut layout = ColumnLayout::default();
        layout.hidden.insert("authors".into());
        let keys = layout.visible_keys((true, false, false, true));
        assert_eq!(keys.last(), Some(&"doi"));
        let mut widths = vec![-1.0; keys.len()];
        *widths.last_mut().unwrap() = 196.0;
        layout.update_widths(&keys, &widths);
        let keys = layout.visible_keys((false, false, false, true));
        assert_eq!(layout.widths[keys.last().unwrap().to_owned()], 196);
        layout.update_widths(&keys, &vec![-1.0; keys.len()]);
        assert!(layout.widths.is_empty());
    }
}
