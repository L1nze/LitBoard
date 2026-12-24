//! 批量元数据字段验证、应用及影响预览。

use crate::governance_merge::parse_csv_tokens;
use litboard_model::{PaperSnapshot, clean_venue, normalize_paper, parse_creator_name};
use litboard_ui::{BulkEditDraft, BulkField, PaperFieldEdits};
use std::collections::BTreeMap;
use litboard_ui::{UiLanguage, research_view::t};

/// 将兼容入口的旧编辑草稿转为通用字段更新。
pub(super) fn legacy_fields(draft: BulkEditDraft) -> PaperFieldEdits {
    let mut edits = PaperFieldEdits::new();
    for (field, value, clear) in [
        (BulkField::Status, draft.status, false),
        (BulkField::Year, draft.year, draft.clear_year),
        (BulkField::Venue, draft.venue, draft.clear_venue),
        (BulkField::AddTags, draft.add_tags, false),
        (BulkField::RemoveTags, draft.remove_tags, false),
    ] {
        if clear || !value.trim().is_empty() {
            edits.insert(field, if clear { String::new() } else { value });
        }
    }
    if let Some(rating) = draft.rating {
        edits.insert(BulkField::Rating, rating.min(5).to_string());
    }
    edits
}

/// 整批拒绝无效年份、评分或阅读状态。
pub(super) fn validate(fields: &PaperFieldEdits, lang: UiLanguage) -> Result<(), &'static str> {
    for (field, value) in fields {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match field {
            BulkField::Status if !matches!(value, "unread" | "reading") => return Err(t(lang, "请选择有效阅读状态", "Select a valid reading status")),
            BulkField::Year if !value.parse::<i64>().is_ok_and(|year| (1000..=3000).contains(&year)) => {
                return Err(t(lang, "年份须为 1000 到 3000 的整数", "Year must be an integer from 1000 to 3000"));
            }
            BulkField::Rating if !value.parse::<u8>().is_ok_and(|rating| rating <= 5) => return Err(t(lang, "评分须为 0 到 5 的整数", "Rating must be an integer from 0 to 5")),
            _ => {}
        }
    }
    Ok(())
}

/// 应用已校验字段并保留文献其余内容。
pub(crate) fn apply_fields(paper: &mut PaperSnapshot, fields: &PaperFieldEdits) {
    for (&field, value) in fields {
        let value = value.trim();
        match field {
            BulkField::Status => paper.status = if value.is_empty() { "unread" } else { value }.into(),
            BulkField::Rating => paper.rating = value.parse().unwrap_or(0),
            BulkField::Year => apply_year(paper, value),
            BulkField::Venue => apply_venue(paper, value),
            BulkField::Title => paper.title = value.into(),
            BulkField::Authors => apply_authors(paper, value),
            BulkField::Doi => paper.doi = value.into(),
            BulkField::Abstract => paper.abstract_text = value.into(),
            BulkField::Language => paper.language = value.into(),
            BulkField::Tags => paper.tags = parse_csv_tokens(value),
            BulkField::AddTags => paper.tags.extend(parse_csv_tokens(value)),
            BulkField::RemoveTags => {
                let remove = parse_csv_tokens(value);
                paper.tags.retain(|tag| !remove.contains(tag));
            }
        }
    }
    normalize_paper(paper);
}

/// 修改年份时同步日期，保留同年完整日期。
fn apply_year(paper: &mut PaperSnapshot, raw: &str) {
    let year = raw.parse().ok();
    if paper.year != year {
        paper.year = year;
        paper.date = raw.into();
    }
}

/// 刊名变化后清除原刊分区。
fn apply_venue(paper: &mut PaperSnapshot, raw: &str) {
    let venue = clean_venue(raw);
    if venue.to_lowercase() != paper.venue.to_lowercase() {
        paper.journal_rank = None;
        paper.journal_rank_checked_at = None;
    }
    paper.venue = venue;
}

/// 替换作者时保留编辑者等非作者角色。
fn apply_authors(paper: &mut PaperSnapshot, raw: &str) {
    let authors: Vec<_> = raw.split([';', '；', '\n']).map(str::trim)
        .filter(|author| !author.is_empty()).map(str::to_owned).collect();
    if authors != paper.authors {
        paper.creators.retain(|creator| creator.creator_type != "author");
        paper.creators.extend(authors.iter().filter_map(|author| parse_creator_name(author)));
        paper.authors = authors;
    }
}

/// 预览只显示有限数量的当前不同值。
pub(super) fn distribution(papers: &[&PaperSnapshot], fields: &PaperFieldEdits, lang: UiLanguage) -> Vec<String> {
    fields.keys().map(|&field| {
        let mut counts = BTreeMap::new();
        for paper in papers {
            let value = distinct_value(paper, field, lang);
            *counts.entry(value).or_insert(0usize) += 1;
        }
        let total = counts.len();
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let sample: Vec<_> = counts.into_iter().take(5).map(|(value, n)| {
            let short: String = value.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(52).collect();
            let short = if short.is_empty() { t(lang, "（空）", "(empty)") } else { &short };
            format!("{short} ×{n}")
        }).collect();
        let more = if total > 5 { " …" } else { "" };
        format!("{}{}{}{more}", field.localized_label(lang), t(lang, "：", ": "), sample.join(t(lang, "、", ", ")))
    }).collect()
}

/// 为各编辑字段提取规范化的当前值。
fn distinct_value(paper: &PaperSnapshot, field: BulkField, lang: UiLanguage) -> String {
    match field {
        BulkField::Title => paper.title.clone(),
        BulkField::Authors => paper.authors.join("; "),
        BulkField::Year => paper.year.map(|year| year.to_string()).unwrap_or_default(),
        BulkField::Venue => paper.venue.clone(),
        BulkField::Status if paper.status == "reading" => t(lang, "在读", "Reading").into(),
        BulkField::Status => t(lang, "未读", "Unread").into(),
        BulkField::Rating => paper.rating.to_string(),
        BulkField::Doi => paper.doi.clone(),
        BulkField::Abstract => paper.abstract_text.clone(),
        BulkField::Language => paper.language.clone(),
        BulkField::Tags | BulkField::AddTags | BulkField::RemoveTags => paper.tags.join(", "),
    }
}
