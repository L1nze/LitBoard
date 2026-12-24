//! 文献扩展列的固定排序键与可见表头位置转换。

use cpui::{Sort, SortDirection};

/// 文献表扩展列的固定排序键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraTableColumn {
    /// 标签。
    Tags = 8,
    /// 添加时间。
    Added,
    /// 修改时间。
    Updated,
    /// DOI 标识符。
    Doi,
}

impl ExtraTableColumn {
    /// 按文献表的显示顺序列出扩展列。
    pub const ALL: [Self; 4] = [Self::Tags, Self::Added, Self::Updated, Self::Doi];

    /// 将固定排序索引还原为扩展列。
    pub fn from_sort_index(index: usize) -> Option<Self> {
        index.checked_sub(Self::Tags as usize).and_then(|i| Self::ALL.get(i).copied())
    }
}

/// 将固定排序键转换为可见表头的位置。
pub(crate) fn visible_sort(sort: Sort, extras: (bool, bool, bool, bool)) -> Option<Sort> {
    if sort.column < ExtraTableColumn::Tags as usize {
        return Some(sort);
    }
    let column = visible_extra_columns(extras).position(|key| key as usize == sort.column)?
        + ExtraTableColumn::Tags as usize;
    Some(Sort { column, ..sort })
}

/// 根据表头点击切换固定字段与排序方向。
pub(crate) fn clicked_sort(
    clicked: Option<Sort>, previous: Option<Sort>, extras: (bool, bool, bool, bool),
) -> Option<Sort> {
    let column = clicked.map(|sort| sort.column);
    let extra = match column {
        Some(index) if index < ExtraTableColumn::Tags as usize => return basic_sort(index, previous),
        Some(index) => visible_extra_columns(extras).nth(index - ExtraTableColumn::Tags as usize)?,
        None => ExtraTableColumn::from_sort_index(previous?.column)?,
    };
    let index = extra as usize;
    let was_descending = previous == Some(Sort::descending(index))
        || previous.is_none() && extra == ExtraTableColumn::Added;
    Some(if was_descending { Sort::ascending(index) } else { Sort::descending(index) })
}

/// 保留普通表头的升序、降序、默认循环。
fn basic_sort(index: usize, previous: Option<Sort>) -> Option<Sort> {
    match previous.filter(|sort| sort.column == index).map(|sort| sort.direction) {
        Some(SortDirection::Ascending) => Some(Sort::descending(index)),
        Some(SortDirection::Descending) => None,
        None => Some(Sort::ascending(index)),
    }
}

/// 按显示顺序迭代可见扩展列。
pub(crate) fn visible_extra_columns((tags, added, updated, doi): (bool, bool, bool, bool)) -> impl Iterator<Item = ExtraTableColumn> {
    ExtraTableColumn::ALL.into_iter().zip([tags, added, updated, doi])
        .filter_map(|(column, shown)| shown.then_some(column))
}
