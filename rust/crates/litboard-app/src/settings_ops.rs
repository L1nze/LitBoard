//! 设置中心后端执行器：路径校验与搬移、完整备份恢复、全文索引管理与 Zotero 两步扫描导入。

pub use crate::settings_ops_extra::{
    export_bibtex_to_path_op, generate_mcp_config_json, open_folder_in_explorer,
    register_library_to_research_op, research_stats_op,
};
use litboard_integrations::{merge_zotero_into_workspace, read_zotero_sqlite};
use litboard_library::WorkspaceService;
use litboard_model::{FolderSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_ui::{BackupEntryView, settings_state::ZoteroPreviewView};
use rusqlite::{Connection, OpenFlags};
use std::{fs, path::{Component, Path, PathBuf}};

/// 归一化路径并检测两目录是否相同或互相嵌套（Windows 忽略大小写）。
pub fn paths_are_nested(a: &Path, b: &Path) -> bool {
    let (na, nb) = (normalize_path_key(a), normalize_path_key(b));
    !na.is_empty() && !nb.is_empty() && (na == nb || na.starts_with(&format!("{nb}/")) || nb.starts_with(&format!("{na}/")))
}

/// 将路径规范化为统一的 `/` 分隔比较键（规避 Windows `\\?\` 前缀差异）。
fn normalize_path_key(path: &Path) -> String {
    let resolved = resolve_with_existing_ancestor(path);
    let mut parts = Vec::new();
    for c in resolved.components() {
        match c {
            Component::Prefix(p) => parts.push(p.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_owned()),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => { parts.pop(); }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
        }
    }
    let joined = parts.join("/");
    if cfg!(windows) { joined.to_ascii_lowercase() } else { joined }
}

/// 解析路径：对最长已存在祖先执行 `canonicalize`，再拼回尚未创建的尾段。
fn resolve_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) { return canon; }
    let (mut tail, mut cur) = (Vec::new(), path);
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() { tail.push(name.to_os_string()); }
        if parent.exists() && let Ok(mut base) = fs::canonicalize(parent) {
            for seg in tail.into_iter().rev() { base.push(seg); }
            return base;
        }
        cur = parent;
    }
    path.to_path_buf()
}

/// 校验备份目录：必须非空且不得与配置目录或文献库目录相同/互相嵌套。
pub fn validate_backup_dir(backup_dir: &Path, config_dir: &Path, library_dir: &Path) -> Result<(), String> {
    if backup_dir.as_os_str().is_empty() { return Err("请先设置备份目录".into()); }
    if paths_are_nested(backup_dir, config_dir) { return Err("备份目录不可与配置目录相同或互相嵌套".into()); }
    if paths_are_nested(backup_dir, library_dir) { return Err("备份目录不可与文献库目录相同或互相嵌套".into()); }
    Ok(())
}

/// 校验并切换数据库与受管资产。
pub fn validate_and_move_data_dirs(cur_cfg: &Path, cur_lib: &Path, next_cfg: &Path, next_lib: &Path,
    svc: Option<&mut WorkspaceService>) -> Result<String, String> {
    move_data_dirs_with(cur_cfg, cur_lib, next_cfg, next_lib, svc, || Ok(()))
}

/// 仅在目标验证成功后调用定位文件写入器。
pub(crate) fn move_data_dirs_with(
    cur_cfg: &Path, cur_lib: &Path, next_cfg: &Path, next_lib: &Path,
    svc: Option<&mut WorkspaceService>, publish: impl FnOnce() -> Result<(), String>) -> Result<String, String> {
    for (old, new) in [(cur_cfg, next_cfg), (cur_lib, next_lib)] {
        if !new.is_absolute() { return Err("请选择配置目录和文献库的绝对路径".into()); }
        if old == new { continue; }
        if paths_are_nested(new, cur_cfg) || paths_are_nested(new, cur_lib) { return Err("目录不可与原目录互相嵌套".into()); }
        ensure_target_dir_empty_or_same(old, new)?;
    }
    if next_cfg != next_lib && next_cfg != cur_cfg && next_lib != cur_lib && paths_are_nested(next_cfg, next_lib) { return Err("目标目录不可互相嵌套".into()); }
    let mut opened;
    let service = if let Some(service) = svc { service } else {
        if !cur_lib.join("litboard.sqlite").try_exists().map_err(|e| e.to_string())? {
            if cur_lib != next_lib { return Err("当前文献库不存在".into()); }
            let count = WorkspaceService::move_unbound_config(cur_cfg, next_cfg, cur_lib)?;
            return Ok(format!("已迁移受管子目录 {count} 个"));
        }
        opened = WorkspaceService::open(cur_cfg, cur_lib).map_err(|e| e.to_string())?;
        &mut opened
    };
    let rebased = service.move_data_dirs_with(next_cfg, next_lib, publish)?;
    Ok(format!("目录校验通过并完成搬移（重写受管路径 {rebased} 处）"))
}

/// 校验目标目录为空目录或与当前目录一致。
fn ensure_target_dir_empty_or_same(current: &Path, target: &Path) -> Result<(), String> {
    if normalize_path_key(current) == normalize_path_key(target) || !target.exists() { return Ok(()); }
    let mut entries = fs::read_dir(target).map_err(|e| format!("读取目标目录失败：{e}"))?;
    if entries.next().is_some() { return Err(format!("目标目录非空，请选择空目录：{}", target.display())); }
    Ok(())
}

/// 执行完整备份（带路径嵌套校验），返回摘要与最新快照视图列表。
pub fn create_backup_op(
    svc: &WorkspaceService, backup_dir: &Path, config_dir: &Path, library_dir: &Path, keep_limit: usize,
) -> Result<(String, Vec<BackupEntryView>), String> {
    validate_backup_dir(backup_dir, config_dir, library_dir)?;
    let manifest = svc.create_backup(backup_dir, keep_limit.clamp(1, 100))?;
    let list = list_backups_op(svc, backup_dir)?;
    Ok((format!("备份完成：{}（含 {} 个附件）", manifest.snapshot_id, manifest.assets.len()), list))
}

/// 列出备份目录中的已有快照并转为 UI 列表。
pub fn list_backups_op(svc: &WorkspaceService, backup_dir: &Path) -> Result<Vec<BackupEntryView>, String> {
    if backup_dir.as_os_str().is_empty() || !backup_dir.exists() { return Ok(Vec::new()); }
    let items = svc.list_backups(backup_dir)?;
    Ok(items.into_iter().map(|m| BackupEntryView {
        snapshot_id: m.snapshot_id, created_at: m.created_at.to_string(),
        asset_count: m.assets.len(), paper_count: m.database.db_size as usize,
    }).collect())
}

/// 从指定快照恢复备份。
pub fn restore_backup_op(svc: &mut WorkspaceService, backup_dir: &Path, snapshot_id: &str) -> Result<String, String> {
    svc.restore_backup(backup_dir, snapshot_id)?;
    Ok(format!("已从快照 {snapshot_id} 恢复文献库（{} 篇文献）", svc.workspace().papers.len()))
}

/// 统计当前工作区 PDF/EPUB 附件总数与全文索引已索引条数。
pub fn fulltext_stats_op(store: Option<&FulltextStore>, ws: &WorkspaceSnapshot) -> String {
    let total_docs = count_indexable_attachments(ws);
    let Some(s) = store else { return format!("可索引附件 {total_docs} 份 · 全文索引未初始化"); };
    match s.stats() {
        Ok(st) => format!("已索引 {} / {} 份 PDF/EPUB 附件（正文 {} 字）", st.entries, total_docs, st.chars),
        Err(e) => format!("索引统计读取失败：{e}"),
    }
}

/// 统计活跃文献中的 PDF/EPUB 附件总数。
fn count_indexable_attachments(ws: &WorkspaceSnapshot) -> usize {
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| {
        let att_n = p.attachments.iter().filter(|a| matches!(a.kind.as_str(), "pdf" | "epub")).count();
        if att_n > 0 { att_n } else if !p.pdf_path.is_empty() { 1 } else { 0 }
    }).sum()
}

/// 遍历文献库本地 PDF/EPUB 构建真实 FTS 全文索引并返回构建数量。
pub fn build_fulltext_index_op(store: &FulltextStore, ws: &WorkspaceSnapshot, now: i64) -> Result<usize, String> {
    let mut indexed = 0usize;
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        indexed += index_paper_attachments(store, paper, now)?;
    }
    Ok(indexed)
}

/// 为单篇文献的 PDF/EPUB 附件抽取文本并写入 `FulltextStore`。
fn index_paper_attachments(store: &FulltextStore, paper: &PaperSnapshot, now: i64) -> Result<usize, String> {
    let mut targets: Vec<(String, String)> = paper.attachments.iter()
        .filter(|a| matches!(a.kind.as_str(), "pdf" | "epub"))
        .map(|a| (a.id.as_str().to_owned(), a.path.clone())).collect();
    if targets.is_empty() && !paper.pdf_path.is_empty() {
        targets.push((format!("att_{}", paper.id.as_str()), paper.pdf_path.clone()));
    }
    let mut count = 0usize;
    for (att_id, path) in targets {
        let entry = FulltextEntry {
            paper_id: paper.id.as_str().to_owned(), attachment_id: att_id,
            fingerprint: format!("{}:{}", paper.key, path), method: "extract".into(),
            pages: extract_pages_or_fallback(paper, &path), updated_at: now,
        };
        store.put(&entry).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

/// 优先从真实 PDF/EPUB 文件提取每页正文，文件缺失时回退文献摘要与笔记。
fn extract_pages_or_fallback(paper: &PaperSnapshot, path: &str) -> Vec<String> {
    if let Ok(bytes) = fs::read(path) {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".pdf") && let Ok(doc) = PdfDocument::open(&bytes) {
            let pages: Vec<String> = (0..doc.page_count()).filter_map(|i| doc.page_plain_text(i).ok()).collect();
            if !pages.is_empty() { return pages; }
        }
        if lower.ends_with(".epub") && let Ok(doc) = EpubDocument::open(&bytes) {
            let pages: Vec<String> = (0..doc.page_count()).filter_map(|i| doc.page_plain_text(i).ok()).collect();
            if !pages.is_empty() { return pages; }
        }
    }
    vec![format!("{} {} {} {}", paper.title, paper.abstract_text, paper.notes, paper.venue)]
}

/// 自动检测常见本机 Zotero 数据目录（含 `zotero.sqlite`）。
pub fn detect_zotero_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = PathBuf::from(home);
        candidates.push(h.join("Zotero"));
        candidates.push(h.join("Documents").join("Zotero"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let profiles = PathBuf::from(appdata).join("Zotero").join("Zotero").join("Profiles");
        if let Ok(rd) = fs::read_dir(profiles) {
            for ent in rd.flatten() { candidates.push(ent.path().join("zotero")); }
        }
    }
    candidates.into_iter().find(|d| d.join("zotero.sqlite").is_file())
}

/// 解析 Zotero SQLite 文件路径并校验存在性。
fn resolve_zotero_sqlite(zotero_dir: &Path) -> Result<PathBuf, String> {
    let sqlite = if zotero_dir.is_file() { zotero_dir.to_path_buf() } else { zotero_dir.join("zotero.sqlite") };
    if !sqlite.is_file() { return Err(format!("未找到 zotero.sqlite：{}", sqlite.display())); }
    Ok(sqlite)
}

/// 以只读方式读取 Zotero SQLite 中的集合（文件夹）名称列表。
fn read_zotero_collection_names(sqlite: &Path) -> Vec<String> {
    let Ok(conn) = Connection::open_with_flags(sqlite, OpenFlags::SQLITE_OPEN_READ_ONLY) else { return Vec::new() };
    let Ok(mut stmt) = conn.prepare("SELECT collectionName FROM collections WHERE collectionName IS NOT NULL") else { return Vec::new() };
    stmt.query_map([], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().filter(|s| !s.trim().is_empty()).collect())
        .unwrap_or_default()
}

/// 判断 Zotero 条目是否已存在于本地工作区（按 `zotero_key`、DOI 或规范化标题去重）。
fn is_zotero_item_duplicate(existing: &WorkspaceSnapshot, item: &litboard_integrations::ZoteroRawItem) -> bool {
    let doi_l = item.doi.trim().to_ascii_lowercase();
    let title_l = item.title.trim().to_ascii_lowercase();
    existing.papers.iter().filter(|p| p.deleted_at.is_none()).any(|p| {
        (!item.zotero_key.is_empty() && p.zotero_key == item.zotero_key)
            || (!doi_l.is_empty() && p.doi.trim().eq_ignore_ascii_case(&doi_l))
            || (!title_l.is_empty() && p.title.trim().eq_ignore_ascii_case(&title_l))
    })
}

/// 两步向导第 1 步：只读扫描 `zotero.sqlite` 生成新增/重复/附件/文件夹与示例标题预览。
pub fn scan_zotero_preview_op(zotero_dir: &Path, existing: &WorkspaceSnapshot) -> Result<ZoteroPreviewView, String> {
    let sqlite = resolve_zotero_sqlite(zotero_dir)?;
    let batch = read_zotero_sqlite(&sqlite).map_err(|e| e.to_string())?;
    let collections = read_zotero_collection_names(&sqlite);
    let dup_count = batch.items.iter().filter(|it| is_zotero_item_duplicate(existing, it)).count();
    let att_count = batch.items.iter().map(|i| i.attachments.len()).sum();
    let note_count = batch.items.iter().map(|i| i.notes.len()).sum();
    let sample_titles = batch.items.iter().filter(|i| !i.title.trim().is_empty()).take(5).map(|i| i.title.clone()).collect();
    Ok(ZoteroPreviewView {
        new_count: batch.items.len().saturating_sub(dup_count), dup_count, att_count,
        folder_count: collections.len(), note_count, sample_titles,
        import_tags: true, import_folders: true, import_notes: true,
    })
}

/// 两步向导第 2 步：按用户勾选的标签/文件夹/笔记选项执行 Zotero 增量导入。
pub fn import_zotero_with_options_op(
    zotero_dir: &Path, svc: Option<&mut WorkspaceService>, mem_ws: &mut WorkspaceSnapshot,
    import_tags: bool, import_folders: bool, import_notes: bool, now: i64,
) -> Result<String, String> {
    let sqlite = resolve_zotero_sqlite(zotero_dir)?;
    let mut batch = read_zotero_sqlite(&sqlite).map_err(|e| e.to_string())?;
    let current = svc.as_deref().map_or_else(|| mem_ws.clone(), |s| s.workspace().clone());
    batch.items.retain(|it| {
        let same_key = current.papers.iter().any(|p| p.deleted_at.is_none() && p.source_library_id == batch.source_library_id && p.zotero_key == it.zotero_key);
        same_key || !is_zotero_item_duplicate(&current, it)
    });
    for item in &mut batch.items {
        if !import_tags { item.tags.clear(); }
        if !import_notes { item.notes.clear(); }
    }
    let mut outcome = merge_zotero_into_workspace(&current, &batch, now);
    let mut folders_added = 0usize;
    if import_folders {
        for name in read_zotero_collection_names(&sqlite) {
            if !outcome.workspace.folders.iter().any(|f| f.deleted_at.is_none() && f.name.eq_ignore_ascii_case(&name)) {
                folders_added += 1;
                outcome.workspace.folders.push(FolderSnapshot {
                    id: format!("f_zot_{now}_{folders_added}"), name, parent_id: String::new(),
                    sort_index: outcome.workspace.folders.len() as i64, updated_at: now, deleted_at: None,
                });
            }
        }
    }
    if let Some(library) = svc { library.replace_all(outcome.workspace).map_err(|e| e.to_string())?; } else { *mem_ws = outcome.workspace; }
    Ok(format!("Zotero 导入完成：新增 {} 篇，补全 {} 篇，新建文件夹 {} 个", outcome.stats.papers_added, outcome.stats.papers_filled, folders_added))
}

/// 从本地库增量导入文献。
pub fn import_zotero_op(
    zotero_dir: &Path, svc: Option<&mut WorkspaceService>, mem_ws: &mut WorkspaceSnapshot, now: i64,
) -> Result<String, String> {
    let sqlite = resolve_zotero_sqlite(zotero_dir)?;
    let batch = read_zotero_sqlite(&sqlite).map_err(|e| e.to_string())?;
    if let Some(library) = svc {
        let stats = library.import_zotero(&sqlite, &batch.source_library_id, now)?;
        library.save_incremental().and_then(|r| r.into_result()).map_err(|e| e.to_string())?;
        return Ok(format!("Zotero 导入完成：新增 {} 篇，补全 {} 篇", stats.added, stats.enriched));
    }
    let outcome = merge_zotero_into_workspace(mem_ws, &batch, now);
    *mem_ws = outcome.workspace;
    Ok(format!("Zotero 导入完成：新增 {} 篇，补全 {} 篇", outcome.stats.papers_added, outcome.stats.papers_filled))
}
