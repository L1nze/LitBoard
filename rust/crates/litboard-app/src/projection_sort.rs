//! 文献表按真实字段稳定排序，再应用检索和视图优先级。

use super::super::{FilterParams, rank_quality_score};
use cpui::{Sort, SortDirection};
use litboard_ui::{LibraryScope, PaperRowView, state::ExtraTableColumn};
use std::cmp::{Ordering, Reverse};

type ScoredRow = (PaperRowView, usize);

/// 应用字段、检索相关度与最近阅读顺序。
pub(super) fn order_rows(rows: &mut [ScoredRow], params: &FilterParams<'_>) {
    if let Some(sort) = params.sort {
        apply_sort(rows, sort);
        if !params.search_sort_override {
            rows.sort_by_key(|(_, score)| Reverse(*score));
        }
    } else {
        rows.sort_by_key(|(row, score)| Reverse((*score, row.added_at)));
    }
    if params.scope == LibraryScope::Recent {
        rows.sort_by_key(|(row, _)| Reverse(row.last_read_at));
    }
}

/// 按指定字段排序，缺失年份始终沉底。
fn apply_sort(rows: &mut [ScoredRow], sort: Sort) {
    if let Some(column) = ExtraTableColumn::from_sort_index(sort.column) {
        sort_extra(rows, sort.direction, column);
        return;
    }
    rows.sort_by_key(|(row, _)| Reverse(row.added_at));
    rows.sort_by(|(a, _), (b, _)| {
        let ord = match sort.column {
            1 => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            2 => (a.status == "reading").cmp(&(b.status == "reading")),
            3 => first_author(a).cmp(&first_author(b)),
            4 => match (a.year, b.year) {
                (None, Some(_)) => return Ordering::Greater,
                (Some(_), None) => return Ordering::Less,
                _ => a.year.cmp(&b.year),
            },
            5 => a.venue.to_lowercase().cmp(&b.venue.to_lowercase()),
            6 => rank_quality_score(&a.journal_rank).cmp(&rank_quality_score(&b.journal_rank)),
            7 => a.rating.cmp(&b.rating),
            _ => a.id.cmp(&b.id),
        };
        sort.order(ord)
    });
}

/// 使用标签全串、毫秒时间戳或 DOI 排序。
fn sort_extra(rows: &mut [ScoredRow], direction: SortDirection, column: ExtraTableColumn) {
    match column {
        ExtraTableColumn::Tags => sort_nonempty(rows, direction, |row| {
            row.tags.iter().any(|tag| !tag.trim().is_empty())
                .then(|| row.tags.join(", ").to_lowercase())
        }),
        ExtraTableColumn::Added => sort_nonempty(rows, direction, |row| (row.added_at > 0).then_some(row.added_at)),
        ExtraTableColumn::Updated => sort_nonempty(rows, direction, |row| (row.updated_at > 0).then_some(row.updated_at)),
        ExtraTableColumn::Doi => sort_nonempty(rows, direction, |row| {
            let doi = row.doi.trim();
            (!doi.is_empty()).then(|| doi.to_lowercase())
        }),
    }
}

/// 两种方向都令空字段沉底并保持等值顺序。
fn sort_nonempty<K: Ord>(rows: &mut [ScoredRow], direction: SortDirection, key: impl Fn(&PaperRowView) -> Option<K>) {
    match direction {
        SortDirection::Ascending => rows.sort_by_cached_key(|(row, _)| {
            let value = key(row);
            (value.is_none(), value)
        }),
        SortDirection::Descending => rows.sort_by_cached_key(|(row, _)| {
            let value = key(row);
            (value.is_none(), Reverse(value))
        }),
    }
}

/// 提取首位作者并转为小写排序键。
fn first_author(row: &PaperRowView) -> String {
    row.author_input.split(';').next().unwrap_or("").trim().to_lowercase()
}
