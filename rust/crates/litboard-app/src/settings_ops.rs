//! 设置中心后端执行器：路径校验与搬移、全文索引管理与 Zotero 两步扫描导入。

pub use crate::settings_ops_extra::{
    export_bibtex_to_path_op, generate_mcp_config_json, open_folder_in_explorer,
    register_library_to_research_op, research_stats_op,
};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
#[path = "zotero_local_import.rs"]
mod zotero_local_import;
pub use zotero_local_import::{scan_zotero_preview_op, import_zotero_with_options_op, import_zotero_op};
pub(crate) use zotero_local_import::import_zotero_report_op;
use litboard_pdf_sys::extract_pdf_plain_text_pages;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_search::{FulltextEntry, FulltextStore};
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

/// 拒绝不同来源根目录互相嵌套，避免重复复制数据库。
fn validate_move_sources(cur_cfg: &Path, cur_lib: &Path) -> Result<(), String> {
    let (cfg, lib) = (normalize_path_key(cur_cfg), normalize_path_key(cur_lib));
    if cfg != lib && paths_are_nested(cur_cfg, cur_lib) {
        return Err("原配置目录与文献库目录互相嵌套，无法安全搬移".into());
    }
    Ok(())
}

/// 校验并切换数据库与受管资产。
pub fn validate_and_move_data_dirs(cur_cfg: &Path, cur_lib: &Path, next_cfg: &Path, next_lib: &Path,
    svc: Option<&mut WorkspaceService>) -> Result<String, String> {
    validate_move(cur_cfg, cur_lib, next_cfg, next_lib)?;
    move_data_dirs_with(cur_cfg, cur_lib, next_cfg, next_lib, svc, || Ok(()))
}

/// 在预占实例和创建目标目录前校验路径。
pub(crate) fn validate_move(cur_cfg: &Path, cur_lib: &Path, next_cfg: &Path, next_lib: &Path) -> Result<(), String> {
    if cur_cfg != next_cfg || cur_lib != next_lib { validate_move_sources(cur_cfg, cur_lib)?; }
    for (old, new) in [(cur_cfg, next_cfg), (cur_lib, next_lib)] {
        if !new.is_absolute() { return Err("请选择数据目录的绝对路径".into()); }
        litboard_db::validate_research_directory(new).map_err(|e| e.to_string())?;
        if old == new { continue; }
        if paths_are_nested(new, cur_cfg) || paths_are_nested(new, cur_lib) { return Err("目录不可与原目录互相嵌套".into()); }
        ensure_target_dir_empty_or_same(old, new)?;
    }
    if next_cfg != next_lib && next_cfg != cur_cfg && next_lib != cur_lib && paths_are_nested(next_cfg, next_lib) { return Err("目标目录不可互相嵌套".into()); }
    Ok(())
}

/// 校验副本后发布已检查的目标路径。
pub(crate) fn move_data_dirs_with(
    cur_cfg: &Path, cur_lib: &Path, next_cfg: &Path, next_lib: &Path,
    svc: Option<&mut WorkspaceService>, publish: impl FnOnce() -> Result<(), String>) -> Result<String, String> {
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

/// 优先从真实 PDF/EPUB 文件单次提取每页正文，文件缺失时回退文献摘要与笔记。
fn extract_pages_or_fallback(paper: &PaperSnapshot, path: &str) -> Vec<String> {
    if let Ok(bytes) = fs::read(path) {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".pdf") && let Ok(pages) = extract_pdf_plain_text_pages(&bytes, 400)
            && !pages.is_empty()
        {
            return pages;
        }
        if lower.ends_with(".epub") && let Ok(doc) = EpubDocument::open(&bytes) {
            let pages: Vec<String> = (0..doc.page_count().min(400)).filter_map(|i| doc.research_page_text(i).ok()).collect();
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
