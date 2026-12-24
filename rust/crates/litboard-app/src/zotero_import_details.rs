//! Zotero 未导入条目、字段差异与现有附件补缺明细。

use super::*;
use litboard_model::AttachmentSnapshot;

/// 完整标明被去重策略跳过的文献和子记录。
pub(super) fn record_skipped_item(item: &ZoteroRawItem, reason: &str, issues: &mut Vec<ZoteroIssue>) {
    issues.push(ZoteroIssue::new("skipped", "paper", &item.zotero_key, "", reason));
    for (entity, key) in item.attachments.iter().map(|a| ("attachment", &a.zotero_key))
        .chain(item.annotations.iter().map(|a| ("annotation", &a.zotero_key)))
        .chain(item.notes.iter().map(|n| ("note", &n.zotero_key))) {
        issues.push(ZoteroIssue::new("skipped", entity, key, &item.zotero_key, reason));
    }
}

/// 合并后按原始键清点实际结果，并补挂已重新下载而原库路径缺失的文件。
pub(super) fn collect_merge_details(current: &WorkspaceSnapshot, next: &mut WorkspaceSnapshot,
    batch: &ZoteroImportBatch, issues: &mut Vec<ZoteroIssue>, root: Option<&Path>, writes: &mut AssetWrites, source_dir: &Path) {
    let source = &batch.source_library_id;
    for item in &batch.items {
        let old = exact_target(current, source, item);
        if let Some(local) = old { record_conflicts(local, item, issues); }
        let Some(paper) = next.papers.iter_mut().find(|p| p.deleted_at.is_none() && p.source_library_id == *source && p.zotero_key == item.zotero_key) else {
            record_skipped_item(item, "文献未能合并，所属记录未导入", issues);
            continue;
        };
        reconcile_paper_assets(paper, old, item, root, writes, issues);
        for note in &item.notes {
            if let Some(target) = next.notes.iter_mut().find(|n| n.deleted_at.is_none() && n.source_library_id.as_deref() == Some(source) && n.zotero_key.as_deref() == Some(&note.zotero_key)) {
                note_assets::import_note_images(target, note, source_dir, root, writes, issues);
            } else {
                issues.push(ZoteroIssue::new("failed", "note", &note.zotero_key, &item.zotero_key, "笔记未能导入"));
            }
        }
    }
}

/// 按附件与批注来源键核对导入资源。
fn reconcile_paper_assets(paper: &mut PaperSnapshot, old: Option<&PaperSnapshot>, item: &ZoteroRawItem, root: Option<&Path>, writes: &mut AssetWrites, issues: &mut Vec<ZoteroIssue>) {
    let source = &paper.source_library_id;
    for asset in &item.attachments {
        let existing = old.and_then(|p| p.attachments.iter().find(|a| a.source_library_id == *source && a.zotero_key.as_deref() == Some(&asset.zotero_key)));
        match paper.attachments.iter_mut().find(|a| a.source_library_id == *source && a.zotero_key.as_deref() == Some(&asset.zotero_key)) {
            Some(att) => reconcile_attachment(att, existing, asset, (&item.zotero_key, paper.id.as_str()), root, writes, issues),
            None => issues.push(ZoteroIssue::new("failed", "attachment", &asset.zotero_key, &item.zotero_key, "附件记录未能导入")),
        }
    }
    for ann in &item.annotations {
        if let Some(target) = paper.pdf_annotations.iter_mut().find(|a| a.source_library_id.as_deref() == Some(source) && a.zotero_key.as_deref() == Some(&ann.zotero_key)) {
            reconcile_annotation(target, ann, &item.zotero_key, root, writes, issues);
        } else {
            issues.push(ZoteroIssue::new("skipped", "annotation", &ann.zotero_key, &item.zotero_key, "批注未导入，所属附件缺失或键无效"));
        }
    }
}

/// 保留有效本机附件，核验指纹后复制或引用。
fn reconcile_attachment(att: &mut AttachmentSnapshot, old: Option<&AttachmentSnapshot>, raw: &litboard_integrations::ZoteroRawAttachment,
    (parent, paper_id): (&str, &str), root: Option<&Path>, writes: &mut AssetWrites, issues: &mut Vec<ZoteroIssue>) {
    let valid = old.is_some_and(|a| assets::asset_exists(Path::new(&a.path), &a.kind));
    if raw.source_path.is_empty() {
        if valid { retain_existing_report(att, raw, parent, issues); }
        return;
    }
    let result = reconcile_path(att, old, raw, paper_id, root, writes);
    match result {
        Ok(changed) if changed && old.is_some() && !valid => issues.push(ZoteroIssue::new("restored", "attachment", &raw.zotero_key, parent, "已补齐本机附件路径")),
        Ok(_) => (),
        Err((category, detail)) => {
            if old.is_none() { att.path.clear(); }
            issues.push(ZoteroIssue::new(category, "attachment", &raw.zotero_key, parent, detail));
        }
    }
}

/// 已有有效文件时调整缺失源报告。
fn retain_existing_report(att: &AttachmentSnapshot, raw: &litboard_integrations::ZoteroRawAttachment, parent: &str, issues: &mut [ZoteroIssue]) {
    for issue in issues.iter_mut().filter(|i| i.category == "missing" && i.key == raw.zotero_key && i.parent_key == parent) {
        issue.category = "skipped".into();
        issue.detail = format!("{}：源文件不可用，保留已有本机文件", att.file_name);
    }
}

/// 确认已有内容与源一致后按复制选项补缺。
fn reconcile_path(att: &mut AttachmentSnapshot, old: Option<&AttachmentSnapshot>, raw: &litboard_integrations::ZoteroRawAttachment,
    paper_id: &str, root: Option<&Path>, writes: &mut AssetWrites) -> Result<bool, (&'static str, String)> {
    let src = Path::new(&raw.source_path);
    let hash = assets::asset_hash(src, &raw.kind).map_err(|e| ("missing", e))?;
    if (!att.fingerprint.is_empty() && !att.fingerprint.eq_ignore_ascii_case(&hash)) || att.cloud_hash.as_ref().is_some_and(|h| !h.is_empty() && !h.eq_ignore_ascii_case(&hash)) {
        return Err(("conflict", "源文件内容与已登记指纹不同，保留原记录".into()));
    }
    if let Some(old) = old.filter(|a| assets::asset_exists(Path::new(&a.path), &a.kind)) {
        if assets::asset_hash(Path::new(&old.path), &old.kind).ok().as_deref() != Some(&hash) {
            return Err(("conflict", "已有文件与源文件内容不同，保留本地文件".into()));
        }
        if root.is_none() || Path::new(&old.path).canonicalize().ok() != src.canonicalize().ok() {
            att.fingerprint = hash;
            return Ok(false);
        }
    }
    let path = if let Some(root) = root { writes.store_attachment(root, paper_id, src, &raw.kind, &hash).map_err(|e| ("failed", e))? }
        else { src.to_path_buf() };
    att.path = path.to_string_lossy().into_owned();
    att.fingerprint = hash;
    att.sync_signature.clear();
    Ok(true)
}

/// 补回历史几何及截图，保留已有批注内容。
fn reconcile_annotation(target: &mut litboard_model::AnnotationSnapshot, raw: &litboard_integrations::ZoteroRawAnnotation,
    parent: &str, root: Option<&Path>, writes: &mut AssetWrites, issues: &mut Vec<ZoteroIssue>) {
    if target.position.rects.is_empty() && target.position.points.is_none() && (!raw.rects.is_empty() || raw.points.is_some()) {
        target.position.page_index = raw.page_index;
        target.position.rects.clone_from(&raw.rects);
        target.position.points.clone_from(&raw.points);
        if raw.kind == "snapshot" || raw.kind == "ink" { target.kind.clone_from(&raw.kind); }
    }
    if raw.image_path.is_empty() { return; }
    if let Some(existing) = target.image_path.as_deref().filter(|p| Path::new(p).is_file())
        && (root.is_none() || Path::new(existing).canonicalize().ok() != Path::new(&raw.image_path).canonicalize().ok()) { return; }
    let path = Path::new(&raw.image_path);
    let result = if let Some(root) = root { std::fs::read(path).map_err(|e| e.to_string()).and_then(|bytes| {
        writes.store_bytes(root, Path::new("annotation-images"), path.file_name().and_then(|v| v.to_str()).unwrap_or("image.png"), &bytes)
    }) } else { Ok(path.to_path_buf()) };
    match result {
        Ok(path) => target.image_path = Some(path.to_string_lossy().into_owned()),
        Err(e) => issues.push(ZoteroIssue::new("failed", "annotation-image", &raw.zotero_key, parent, e)),
    }
}

/// 记录本地文献与导入题录中非空字段的差异。
fn record_conflicts(local: &PaperSnapshot, item: &ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    let mut fields = Vec::new();
    for (name, old, incoming) in [("title", &local.title, &item.title), ("venue", &local.venue, &item.venue),
        ("doi", &local.doi, &item.doi), ("abstract", &local.abstract_text, &item.abstract_text)] {
        if !old.is_empty() && !incoming.is_empty() && old != incoming { fields.push(name); }
    }
    for (name, old) in [("date", &local.date), ("url", &local.url), ("volume", &local.volume), ("issue", &local.issue),
        ("pages", &local.pages), ("publisher", &local.publisher), ("place", &local.place), ("edition", &local.edition),
        ("language", &local.language), ("ISSN", &local.issn), ("ISBN", &local.isbn), ("journalAbbreviation", &local.journal_abbreviation),
        ("accessDate", &local.access_date), ("series", &local.series)] {
        if !old.is_empty() && item.fields.get(name).is_some_and(|v| !v.is_empty() && v != old) { fields.push(name); }
    }
    if local.year.is_some() && item.year.is_some() && local.year != item.year { fields.push("year"); }
    if !local.authors.is_empty() && !item.authors.is_empty() && local.authors != item.authors { fields.push("authors"); }
    for field in fields { issues.push(ZoteroIssue::new("conflict", "paper", &item.zotero_key, "", format!("{field}：字段不同，保留本地值"))); }
}
