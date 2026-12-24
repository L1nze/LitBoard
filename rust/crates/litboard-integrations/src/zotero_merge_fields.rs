//! Zotero 元数据字段补缺。

use super::*;

/// 补全 Zotero 向导支持的扩展字段，保留本地非空值。
pub(super) fn fill_extra_fields(paper: &mut PaperSnapshot, item: &ZoteroRawItem) -> bool {
    let mut changed = false;
    for (target, name) in [(&mut paper.url, "url"), (&mut paper.date, "date"), (&mut paper.volume, "volume"),
        (&mut paper.issue, "issue"), (&mut paper.pages, "pages"), (&mut paper.publisher, "publisher"),
        (&mut paper.place, "place"), (&mut paper.edition, "edition"), (&mut paper.language, "language"),
        (&mut paper.issn, "ISSN"), (&mut paper.isbn, "ISBN"), (&mut paper.journal_abbreviation, "journalAbbreviation"),
        (&mut paper.access_date, "accessDate"), (&mut paper.series, "series")] {
        if target.is_empty() && let Some(value) = item.fields.get(name).filter(|v| !v.is_empty()) {
            target.clone_from(value);
            changed = true;
        }
    }
    preserve_source_fields(paper, item) || changed
}

/// 保存源字段及无法映射的 BibTeX 扩展。
fn preserve_source_fields(paper: &mut PaperSnapshot, item: &ZoteroRawItem) -> bool {
    let mut changed = false;
    if !paper.source_meta.contains_key("zoteroFields") && !item.fields.is_empty() {
        paper.source_meta.insert("zoteroFields".into(), serde_json::json!(item.fields));
        changed = true;
    }
    for (name, value) in &item.fields {
        if name != "extra" && !crate::zotero::MAPPED_FIELDS.contains(&name.as_str()) && !value.is_empty() && !paper.bibtex_extra.contains_key(name) {
            paper.bibtex_extra.insert(name.clone(), value.clone());
            changed = true;
        }
    }
    if paper.series.is_empty() && let Some(value) = item.fields.get("seriesTitle") { paper.series.clone_from(value); changed = true; }
    changed
}

/// 解析仅在创建时应用的旧版阅读状态和评分。
pub(super) fn apply_legacy_extra(paper: &mut PaperSnapshot, item: &ZoteroRawItem) {
    let Some(extra) = item.fields.get("extra") else { return };
    let mut remaining = Vec::new();
    for line in extra.lines() {
        let (key, value) = line.split_once(':').unwrap_or(("", ""));
        match key.to_ascii_lowercase().as_str() {
            "litboard status" if matches!(value.trim(), "unread" | "reading" | "read") => paper.status = value.trim().into(),
            "litboard rating" if value.trim().parse::<i64>().is_ok_and(|n| (0..=5).contains(&n)) => paper.rating = value.trim().parse().unwrap_or_default(),
            "litboard markdown" if item.notes.iter().any(|n| n.markdown) => (),
            _ => remaining.push(line),
        }
    }
    if remaining.is_empty() { paper.bibtex_extra.remove("extra"); }
    else { paper.bibtex_extra.insert("extra".into(), remaining.join("\n")); }
}

/// 补充导入文献之间的关联，保留本机关联。
pub(super) fn merge_related(ws: &mut WorkspaceSnapshot, batch: &ZoteroImportBatch) {
    let ids: std::collections::BTreeMap<_, _> = ws.papers.iter().filter(|p| p.deleted_at.is_none() && p.source_library_id == batch.source_library_id)
        .map(|p| (p.zotero_key.clone(), p.id.as_str().to_owned())).collect();
    for raw in &batch.items {
        let Some(id) = ids.get(&raw.zotero_key) else { continue };
        let Some(paper) = ws.papers.iter_mut().find(|p| p.id.as_str() == id) else { continue };
        for related in raw.related_keys.iter().filter_map(|key| ids.get(key)) {
            if !paper.related_ids.contains(related) { paper.related_ids.push(related.clone()); }
        }
    }
}
