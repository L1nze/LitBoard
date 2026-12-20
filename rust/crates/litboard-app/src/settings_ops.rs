//! 设置中心后端执行器：路径校验与搬移、完整备份恢复、全文索引管理与 Zotero 导入。

pub use crate::settings_ops_extra::{
    export_bibtex_to_path_op, generate_mcp_config_json, open_folder_in_explorer,
    register_library_to_research_op, research_stats_op,
};

use litboard_assets::move_managed_dirs;
use litboard_integrations::{merge_zotero_into_workspace, read_zotero_sqlite};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_ui::BackupEntryView;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// 归一化路径并检测两目录是否相同或互相嵌套（Windows 忽略大小写）。
pub fn paths_are_nested(a: &Path, b: &Path) -> bool {
    let na = normalize_path_key(a);
    let nb = normalize_path_key(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    na == nb || na.starts_with(&format!("{nb}/")) || nb.starts_with(&format!("{na}/"))
}

/// 将路径规范化为统一的 `/` 分隔比较键（规避 Windows `\\?\` 前缀差异）。
fn normalize_path_key(path: &Path) -> String {
    let resolved = resolve_with_existing_ancestor(path);
    let mut parts = Vec::new();
    for c in resolved.components() {
        match c {
            Component::Prefix(p) => {
                let raw = p.as_os_str().to_string_lossy();
                parts.push(raw.trim_start_matches(r"\\?\").to_owned());
            }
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
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if parent.exists()
            && let Ok(mut base) = fs::canonicalize(parent)
        {
            for seg in tail.into_iter().rev() {
                base.push(seg);
            }
            return base;
        }
        cur = parent;
    }
    path.to_path_buf()
}

/// 校验备份目录：必须非空且不得与配置目录或文献库目录相同/互相嵌套。
pub fn validate_backup_dir(backup_dir: &Path, config_dir: &Path, library_dir: &Path) -> Result<(), String> {
    if backup_dir.as_os_str().is_empty() {
        return Err("请先设置备份目录".into());
    }
    if paths_are_nested(backup_dir, config_dir) {
        return Err("备份目录不可与配置目录相同或互相嵌套".into());
    }
    if paths_are_nested(backup_dir, library_dir) {
        return Err("备份目录不可与文献库目录相同或互相嵌套".into());
    }
    Ok(())
}

/// 校验本地配置/文献库目录搬移合法性并执行受管目录迁移。
pub fn validate_and_move_data_dirs(
    cur_cfg: &Path,
    cur_lib: &Path,
    next_cfg: &Path,
    next_lib: &Path,
    svc: Option<&mut WorkspaceService>,
) -> Result<String, String> {
    if next_cfg.as_os_str().is_empty() || next_lib.as_os_str().is_empty() {
        return Err("配置目录与文献库目录均不能为空".into());
    }
    if next_cfg != cur_cfg && paths_are_nested(next_cfg, cur_cfg) {
        return Err("新配置目录不能与当前配置目录互相嵌套".into());
    }
    if next_lib != cur_lib && paths_are_nested(next_lib, cur_lib) {
        return Err("新文献库目录不能与当前文献库目录互相嵌套".into());
    }
    ensure_target_dir_empty_or_same(cur_cfg, next_cfg)?;
    ensure_target_dir_empty_or_same(cur_lib, next_lib)?;
    if let Some(library) = svc {
        let rebased = if next_cfg != cur_cfg { library.move_config_dir(next_cfg)? } else { 0 };
        return Ok(format!("目录校验通过并完成搬移（重写受管路径 {rebased} 处）"));
    }
    let moved = if next_cfg != cur_cfg { move_managed_dirs(cur_cfg, next_cfg)?.len() } else { 0 };
    Ok(format!("目录校验通过（搬移受管子目录 {moved} 个）"))
}

/// 校验目标目录为空目录或与当前目录一致。
fn ensure_target_dir_empty_or_same(current: &Path, target: &Path) -> Result<(), String> {
    if normalize_path_key(current) == normalize_path_key(target) || !target.exists() {
        return Ok(());
    }
    let mut entries = fs::read_dir(target).map_err(|e| format!("读取目标目录失败：{e}"))?;
    if entries.next().is_some() {
        return Err(format!("目标目录非空，请选择空目录：{}", target.display()));
    }
    Ok(())
}

/// 执行完整备份（带路径嵌套校验），返回摘要与最新快照视图列表。
pub fn create_backup_op(
    svc: &WorkspaceService,
    backup_dir: &Path,
    config_dir: &Path,
    library_dir: &Path,
    keep_limit: usize,
) -> Result<(String, Vec<BackupEntryView>), String> {
    validate_backup_dir(backup_dir, config_dir, library_dir)?;
    let manifest = svc.create_backup(backup_dir, keep_limit.clamp(1, 100))?;
    let list = list_backups_op(svc, backup_dir)?;
    let msg = format!("备份完成：{}（含 {} 个附件）", manifest.snapshot_id, manifest.assets.len());
    Ok((msg, list))
}

/// 列出备份目录中的已有快照并转为 UI 列表。
pub fn list_backups_op(svc: &WorkspaceService, backup_dir: &Path) -> Result<Vec<BackupEntryView>, String> {
    if backup_dir.as_os_str().is_empty() || !backup_dir.exists() {
        return Ok(Vec::new());
    }
    let items = svc.list_backups(backup_dir)?;
    Ok(items.into_iter().map(|m| BackupEntryView {
        snapshot_id: m.snapshot_id,
        created_at: m.created_at.to_string(),
        asset_count: m.assets.len(),
        paper_count: m.database.db_size as usize,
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
    let Some(s) = store else {
        return format!("可索引附件 {total_docs} 份 · 全文索引未初始化");
    };
    match s.stats() {
        Ok(st) => format!(
            "已索引 {} / {} 份 PDF/EPUB 附件（正文 {} 字）",
            st.entries, total_docs, st.chars
        ),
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
    let mut count = 0usize;
    let mut targets: Vec<(String, String)> = paper.attachments.iter()
        .filter(|a| matches!(a.kind.as_str(), "pdf" | "epub"))
        .map(|a| (a.id.as_str().to_owned(), a.path.clone()))
        .collect();
    if targets.is_empty() && !paper.pdf_path.is_empty() {
        targets.push((format!("att_{}", paper.id.as_str()), paper.pdf_path.clone()));
    }
    for (att_id, path) in targets {
        let pages = extract_pages_or_fallback(paper, &path);
        let entry = FulltextEntry {
            paper_id: paper.id.as_str().to_owned(),
            attachment_id: att_id,
            fingerprint: format!("{}:{}", paper.key, path),
            method: "extract".into(),
            pages,
            updated_at: now,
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
            for ent in rd.flatten() {
                candidates.push(ent.path().join("zotero"));
            }
        }
    }
    candidates.into_iter().find(|d| d.join("zotero.sqlite").is_file())
}

/// 从 Zotero 目录读取 `zotero.sqlite` 并增量合并落盘到当前工作区。
pub fn import_zotero_op(
    zotero_dir: &Path,
    svc: Option<&mut WorkspaceService>,
    mem_ws: &mut WorkspaceSnapshot,
    now: i64,
) -> Result<String, String> {
    let sqlite = if zotero_dir.is_file() { zotero_dir.to_path_buf() } else { zotero_dir.join("zotero.sqlite") };
    if !sqlite.is_file() {
        return Err(format!("未找到 zotero.sqlite：{}", sqlite.display()));
    }
    let batch = read_zotero_sqlite(&sqlite).map_err(|e| e.to_string())?;
    if let Some(library) = svc {
        let stats = library.import_zotero(&sqlite, &batch.source_library_id, now)?;
        library.save_incremental().map_err(|e| e.to_string())?;
        return Ok(format!("Zotero 导入完成：新增 {} 篇，补全 {} 篇", stats.added, stats.enriched));
    }
    let outcome = merge_zotero_into_workspace(mem_ws, &batch, now);
    *mem_ws = outcome.workspace;
    Ok(format!(
        "Zotero 导入完成：新增 {} 篇，补全 {} 篇",
        outcome.stats.papers_added, outcome.stats.papers_filled
    ))
}
