//! Zotero 本地预览与直接导入共用的只读扫描、合并及提交。

use litboard_integrations::{ZoteroImportBatch, ZoteroIssue, ZoteroRawItem, merge_zotero_into_workspace, read_zotero_sqlite_with_report};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_ui::settings_state::{ZoteroPreviewView, ZoteroReportView};
use std::path::{Path, PathBuf};
use crate::zotero_cloud_job::zotero_report::report_view;
#[path = "zotero_folders.rs"]
mod zotero_folders;
#[path = "zotero_import_details.rs"]
mod details;
use details::*;
#[path = "zotero_assets.rs"]
mod assets;
#[path = "zotero_note_assets.rs"]
mod note_assets;
use assets::AssetWrites;

/// 解析Zotero数据目录或数据库文件并确认存在。
fn resolve_zotero_sqlite(dir: &Path) -> Result<PathBuf, String> {
    if dir.as_os_str().is_empty() { return Err("请先选择 Zotero 数据目录".into()); }
    let sqlite = if dir.is_file() { dir.to_path_buf() } else { dir.join("zotero.sqlite") };
    if !sqlite.is_file() { return Err(format!("未找到 zotero.sqlite：{}", sqlite.display())); }
    Ok(sqlite)
}

/// 精确来源键优先，DOI 重复只用于明确跳过，标题不作为身份。
fn exact_target<'a>(ws: &'a WorkspaceSnapshot, source: &str, item: &ZoteroRawItem) -> Option<&'a PaperSnapshot> {
    ws.papers.iter().find(|p| p.deleted_at.is_none() && !item.zotero_key.is_empty() && same_source(&p.source_library_id, source) && p.zotero_key == item.zotero_key)
}

/// 兼容旧版个人库纯数字来源标识。
fn same_source(old: &str, source: &str) -> bool {
    old == source || source.strip_prefix("zotero:") == Some(old)
}

/// 将旧来源标识转换为统一形式，保留实体ID。
fn migrate_legacy_source(ws: &mut WorkspaceSnapshot, source: &str) {
    for paper in &mut ws.papers {
        if !same_source(&paper.source_library_id, source) || paper.zotero_key.is_empty() { continue; }
        paper.source_library_id = source.into();
        let key = paper.zotero_attachment_key.clone();
        migrate_legacy_attachments(paper, source, &key);
        for a in &mut paper.pdf_annotations {
            if a.zotero_key.is_some() && a.source_library_id.as_deref().is_none_or(|s| s.is_empty() || same_source(s, source)) { a.source_library_id = Some(source.into()); }
        }
    }
    for note in &mut ws.notes {
        if note.zotero_key.is_some() && note.source_library_id.as_deref().is_some_and(|s| same_source(s, source)) { note.source_library_id = Some(source.into()); }
    }
}

/// 修复旧版附件来源键与主附件投影。
fn migrate_legacy_attachments(paper: &mut PaperSnapshot, source: &str, primary_key: &str) {
    let primary = paper.attachments.iter().position(|a| a.kind == "pdf");
    for (index, a) in paper.attachments.iter_mut().enumerate() {
        if !a.source_library_id.is_empty() && !same_source(&a.source_library_id, source) { continue; }
        if a.zotero_key.as_deref().is_none_or(str::is_empty) {
            let key = ["zatt_", "zat_", "at_z_"].iter().find_map(|p| a.id.as_str().strip_prefix(p))
                .or_else(|| (primary == Some(index) && !primary_key.is_empty()).then_some(primary_key));
            a.zotero_key = key.filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric())).map(str::to_owned);
        }
        if a.zotero_key.is_some() { a.source_library_id = source.into(); }
    }
}

/// 按非空DOI判断是否已有未删除的重复文献。
fn duplicate_doi(ws: &WorkspaceSnapshot, item: &ZoteroRawItem) -> bool {
    !item.doi.trim().is_empty() && ws.papers.iter().any(|p| p.deleted_at.is_none() && p.doi.trim().eq_ignore_ascii_case(item.doi.trim()))
}

/// 预览使用与实际导入一致的重复判断以及源文件核验。
pub fn scan_zotero_preview_op(dir: &Path, existing: &WorkspaceSnapshot) -> Result<ZoteroPreviewView, String> {
    let sqlite = resolve_zotero_sqlite(dir)?;
    let scanned = read_zotero_sqlite_with_report(&sqlite).map_err(|e| e.to_string())?;
    let batch = scanned.batch;
    if batch.items.is_empty() && scanned.topic_notes.is_empty() && scanned.issues.iter().any(|i| i.category == "failed") {
        return Err("未读取到可导入的 Zotero 条目，源库存在读取失败".into());
    }
    let duplicate = batch.items.iter().filter(|item| exact_target(existing, &batch.source_library_id, item).is_some() || duplicate_doi(existing, item)).count();
    let missing_count = scanned.issues.iter().filter(|issue| issue.category == "missing").count();
    Ok(ZoteroPreviewView {
        source_dir: dir.to_string_lossy().into_owned(), new_count: batch.items.len().saturating_sub(duplicate), dup_count: duplicate,
        att_count: batch.items.iter().map(|i| i.attachments.len()).sum(), folder_count: zotero_folders::count_collections(&sqlite, &batch.source_library_id)?,
        note_count: batch.items.iter().map(|i| i.notes.len()).sum::<usize>() + scanned.topic_notes.len(), missing_count,
        issue_count: scanned.issues.len().saturating_sub(missing_count),
        sample_titles: batch.items.iter().filter(|i| !i.title.trim().is_empty()).take(5).map(|i| i.title.clone()).collect(),
        import_tags: true, import_folders: true, import_notes: true,
    })
}

pub(crate) struct LocalImportResult {
    pub report: ZoteroReportView,
    pub message: String,
}

/// 同一事务用于两步向导及直接导入，只有实际提交后才统计成功项。
pub(crate) fn import_zotero_report_op((dir, copy_root): (&Path, Option<&Path>), svc: Option<&mut WorkspaceService>, mem: &mut WorkspaceSnapshot,
    tags: bool, folders: bool, notes: bool, now: i64) -> Result<LocalImportResult, String> {
    if svc.as_ref().is_some_and(|s| s.has_unsaved_changes()) { return Err("文献库有未保存的更改，请先保存".into()); }
    let version = svc.as_ref().map(|s| s.data_version()).transpose().map_err(|e| e.to_string())?;
    let mut current = svc.as_ref().map_or_else(|| mem.clone(), |s| s.workspace().clone());
    let sqlite = resolve_zotero_sqlite(dir)?;
    let scanned = read_zotero_sqlite_with_report(&sqlite).map_err(|e| e.to_string())?;
    let mut batch = scanned.batch;
    let mut issues = scanned.issues;
    let source_count = batch.items.len() + issues.iter().filter(|i| i.category == "failed" && i.entity == "paper").count();
    migrate_legacy_source(&mut current, &batch.source_library_id);
    prepare_batch(&mut batch, &current, tags, notes, &mut issues);
    let mut outcome = merge_zotero_into_workspace(&current, &batch, now);
    for failure in &outcome.failures { issues.push(ZoteroIssue::new("failed", "paper", &failure.zotero_key, "", &failure.reason)); }
    if tags { merge_tag_colors(&mut outcome.workspace, scanned.tag_colors, now); }
    let folders_added = if folders { zotero_folders::import_zotero_collections(&sqlite, &batch.source_library_id, &mut outcome.workspace, now)? } else { 0 };
    let mut writes = AssetWrites::default();
    let source_dir = sqlite.parent().unwrap_or(dir);
    collect_merge_details(&current, &mut outcome.workspace, &batch, &mut issues, copy_root, &mut writes, source_dir);
    outcome.stats.notes_added += note_assets::import_topic_notes(&mut outcome.workspace, (&batch.source_library_id, &scanned.topic_notes), (source_dir, copy_root), notes, now, &mut writes, &mut issues);
    let all_failed = (!batch.items.is_empty() && outcome.failures.len() == batch.items.len())
        || (batch.items.is_empty() && issues.iter().any(|i| i.category == "failed"));
    let applied = if all_failed && outcome.stats.notes_added == 0 { Err("未读取到可导入的条目".into()) }
        else { commit_import(svc, mem, outcome.workspace, version) };
    if applied.is_ok() { writes.commit(); }
    Ok(final_report(source_count, outcome.stats, folders_added, issues, applied))
}

/// 导入缺少的标签颜色，尊重本地颜色与墓碑。
fn merge_tag_colors(ws: &mut WorkspaceSnapshot, colors: std::collections::BTreeMap<String, String>, now: i64) {
    for (tag, color) in colors {
        if ws.tag_colors.contains_key(&tag) || ws.tag_color_records.iter().any(|r| r.tag == tag) { continue; }
        ws.tag_color_records.push(litboard_model::TagColorRecordSnapshot { tag: tag.clone(), color: color.clone(), updated_at: now, deleted_at: None });
        ws.tag_colors.insert(tag, color);
    }
}

/// 排除重复DOI文献并按选项移除标签和笔记。
fn prepare_batch(batch: &mut ZoteroImportBatch, current: &WorkspaceSnapshot, tags: bool, notes: bool, issues: &mut Vec<ZoteroIssue>) {
    batch.items.retain_mut(|item| {
        if exact_target(current, &batch.source_library_id, item).is_none() && duplicate_doi(current, item) {
            record_skipped_item(item, "已有相同 DOI 的文献，保留本地条目", issues);
            return false;
        }
        if !tags { item.tags.clear(); }
        if !notes {
            for note in &item.notes { issues.push(ZoteroIssue::new("skipped", "note", &note.zotero_key, &item.zotero_key, "用户未选择导入笔记")); }
            item.notes.clear();
        }
        true
    });
}

/// 核对数据库版本后提交导入结果或更新内存库。
fn commit_import(svc: Option<&mut WorkspaceService>, mem: &mut WorkspaceSnapshot, next: WorkspaceSnapshot, version: Option<i64>) -> Result<(), String> {
    if let Some(svc) = svc {
        if next == *svc.workspace() {
            if svc.data_version().map_err(|e| e.to_string())? != version.ok_or("缺少导入前的数据库版本")? {
                return Err("本地文献库已变化，请重新导入".into());
            }
            return Ok(());
        }
        svc.replace_all_if_unchanged(next, version.ok_or("缺少导入前的数据库版本")?).map_err(|e| e.to_string())
    } else {
        *mem = litboard_model::normalize_workspace(next);
        Ok(())
    }
}

/// 根据导入提交结果汇总成功计数、状态及问题报告。
fn final_report(source_count: usize, stats: litboard_integrations::ZoteroMergeStats, folders: usize,
    mut issues: Vec<ZoteroIssue>, applied: Result<(), String>) -> LocalImportResult {
    let mut counts = vec![("sourcePapers".into(), source_count)];
    let (status, message) = if let Err(err) = applied {
        issues.retain(|i| i.category != "restored");
        issues.push(ZoteroIssue::new("failed", "operation", "", "", "导入未能提交到本机文献库"));
        ("failed", format!("导入失败：{err}"))
    } else {
        counts.extend([("papersAdded".into(), stats.papers_added), ("papersFilled".into(), stats.papers_filled),
            ("attachmentsAdded".into(), stats.attachments_added), ("annotationsAdded".into(), stats.annotations_added),
            ("notesAdded".into(), stats.notes_added), ("foldersAdded".into(), folders), ("metadataUnchanged".into(), stats.skipped)]);
        let has_issues = issues.iter().any(|i| matches!(i.category.as_str(), "missing" | "failed" | "unconverted" | "skipped" | "conflict"));
        (if has_issues { "partial" } else { "completed" }, format!("Zotero 导入完成：新增 {} 篇，补全 {} 篇，新建文件夹 {} 个{}", stats.papers_added, stats.papers_filled, folders, if has_issues { "（请核对报告）" } else { "" }))
    };
    for name in ["missing", "failed", "unconverted", "skipped", "conflict", "restored"] { counts.push((name.into(), issues.iter().filter(|i| i.category == name).count())); }
    LocalImportResult { report: report_view("local-import", status, counts, issues), message }
}

/// 保留原设置执行器入口，使用相同的转换与实际提交。
pub fn import_zotero_with_options_op(dir: &Path, svc: Option<&mut WorkspaceService>, mem: &mut WorkspaceSnapshot,
    tags: bool, folders: bool, notes: bool, now: i64) -> Result<String, String> {
    let result = import_zotero_report_op((dir, None), svc, mem, tags, folders, notes, now)?;
    if result.report.status == "failed" { Err(result.message) } else { Ok(result.message) }
}

/// 直接导入沿用向导默认的全部选项。
pub fn import_zotero_op(dir: &Path, svc: Option<&mut WorkspaceService>, mem: &mut WorkspaceSnapshot, now: i64) -> Result<String, String> {
    import_zotero_with_options_op(dir, svc, mem, true, true, true, now)
}
