//! 文件夹递归扫描清单与旧式批量快照入口。

use litboard_assets::sha256_file;
use litboard_model::{
    AttachmentSnapshot, FolderSnapshot, PaperSnapshot, attachment_kind_for_file, normalize_paper,
};
use litboard_types::{AttachmentId, PaperId};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// 待导入的源文件与从拖入根开始的目录名称链。
#[derive(Debug, PartialEq, Eq)]
pub struct FolderDocument {
    /// 原始文档路径，实际入库时由调用方复制至受管区。
    pub path: PathBuf,
    /// 含导入根的目录层级。
    pub folders: Vec<String>,
}

/// 扫描清单与来源读取错误；文件解析由后续逐文档导入负责。
#[derive(Debug, Default)]
pub struct FolderDocumentScan {
    /// 待处理的文件。
    pub documents: Vec<FolderDocument>,
    /// 无法读取的来源及原因，其他可读取分支继续扫描。
    pub errors: Vec<String>,
    /// 跳过的点号隐藏项。
    pub skipped_hidden: usize,
    /// 跳过的不支持格式及特殊文件。
    pub skipped_unsupported: usize,
    /// 跳过的符号链接和重解析点。
    pub skipped_links: usize,
}

#[derive(Default)]
struct ScanBudget {
    files: usize,
    bytes: u64,
}

impl ScanBudget {
    /// 防止超量扫描文件与体积。
    fn record(&mut self, size: u64) -> Result<(), String> {
        self.files += 1;
        self.bytes = self.bytes.saturating_add(size);
        if self.files > 5000 || self.bytes > 5 * 1024 * 1024 * 1024 {
            return Err("文件夹过大（超过 5000 个文件或 5 GB），请分批导入".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod budget_tests {
    use super::ScanBudget;
    /// 精确上限可通过，超出后明确失败。
    #[test]
    fn scan_budget_rejects_excess_files_and_bytes() {
        let mut budget = ScanBudget::default();
        for _ in 0..5000 { budget.record(0).unwrap(); }
        assert!(budget.record(0).unwrap_err().contains("5000"));
        let mut budget = ScanBudget::default();
        budget.record(5 * 1024 * 1024 * 1024).unwrap();
        assert!(budget.record(1).unwrap_err().contains("5 GB"));
    }
}
/// 旧版目录导入支持的文档格式。
pub fn supported_document(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
        matches!(ext.to_ascii_lowercase().as_str(), "pdf" | "epub" | "djvu" | "mobi" | "azw3" | "doc" | "docx" | "odt" | "rtf")
    })
}

/// 识别符号链接和 Windows 联接点。
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // 同时跳过目录联接点等 Windows 重解析点。
        if meta.file_attributes() & 0x400 != 0 { return true; }
    }
    meta.file_type().is_symlink()
}

/// 递归扫描去重后的根目录，扫描阶段不写库。
pub fn scan_document_paths(roots: &[PathBuf], cancel: &AtomicBool) -> Result<FolderDocumentScan, String> {
    let mut scan = FolderDocumentScan::default();
    let dirs = resolve_roots(roots, cancel, &mut scan)?;
    let mut kept: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        check_cancel(cancel)?;
        if kept.iter().any(|parent| dir.starts_with(parent)) {
            continue;
        }
        let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
        walk_documents(&dir, &mut vec![clean_name(&name)], cancel, &mut scan, &mut ScanBudget::default())
            .map_err(|err| format!("{}：{err}", dir.display()))?;
        kept.push(dir);
    }
    check_cancel(cancel)?;
    Ok(scan)
}

/// 去重并归并重叠的导入根目录。
fn resolve_roots(
    roots: &[PathBuf], cancel: &AtomicBool, scan: &mut FolderDocumentScan,
) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    for root in roots {
        check_cancel(cancel)?;
        match resolve_root(root) {
            Ok(Some(dir)) => dirs.push(dir),
            Ok(None) => scan.skipped_links += 1,
            Err(err) => scan.errors.push(err),
        }
    }
    dirs.sort_by_key(|dir| dir.components().count());
    Ok(dirs)
}

/// 核验单个导入路径。
fn resolve_root(root: &Path) -> Result<Option<PathBuf>, String> {
    let meta = fs::symlink_metadata(root)
        .map_err(|err| format!("无法读取 {}：{err}", root.display()))?;
    if is_link(&meta) {
        return Ok(None);
    }
    if !meta.is_dir() {
        return Err(format!("不是目录：{}", root.display()));
    }
    fs::canonicalize(root).map(Some)
        .map_err(|err| format!("无法定位 {}：{err}", root.display()))
}

/// 检查目录扫描是否已取消。
fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) { Err("目录扫描已取消".into()) } else { Ok(()) }
}

/// 清理文件或目录的显示名称。
fn clean_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() { "(未命名)".into() } else { name.chars().take(80).collect() }
}

/// 遍历文档目录并检查取消信号。
fn walk_documents(
    dir: &Path, folders: &mut Vec<String>, cancel: &AtomicBool, scan: &mut FolderDocumentScan,
    budget: &mut ScanBudget,
) -> Result<(), String> {
    if folders.len() > 49 { return Err("目录层级过深（超过 48 层），无法导入".into()); }
    for entry in sorted_entries(dir, cancel, &mut scan.errors)? {
        check_cancel(cancel)?;
        scan_entry(entry, folders, cancel, scan, budget)?;
    }
    Ok(())
}

/// 按稳定顺序读取目录项。
fn sorted_entries(
    dir: &Path, cancel: &AtomicBool, errors: &mut Vec<String>,
) -> Result<Vec<fs::DirEntry>, String> {
    let mut entries = Vec::new();
    let reader = match fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(err) => {
            errors.push(format!("无法扫描 {}：{err}", dir.display()));
            return Ok(entries);
        }
    };
    for entry in reader {
        check_cancel(cancel)?;
        match entry {
            Ok(entry) => entries.push(entry),
            Err(err) => errors.push(format!("无法读取 {} 的目录项：{err}", dir.display())),
        }
    }
    entries.sort_by_key(|entry| entry.file_name());
    Ok(entries)
}

/// 处理单个文件或子目录。
fn scan_entry(
    entry: fs::DirEntry, folders: &mut Vec<String>, cancel: &AtomicBool,
    scan: &mut FolderDocumentScan, budget: &mut ScanBudget,
) -> Result<(), String> {
    if entry.file_name().to_string_lossy().starts_with('.') {
        scan.skipped_hidden += 1;
        return Ok(());
    }
    let path = entry.path();
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) => {
            scan.errors.push(format!("无法读取 {}：{err}", path.display()));
            return Ok(());
        }
    };
    if is_link(&meta) {
        scan.skipped_links += 1;
    } else if meta.is_dir() {
        folders.push(clean_name(&entry.file_name().to_string_lossy()));
        walk_documents(&path, folders, cancel, scan, budget)?;
        folders.pop();
    } else {
        if meta.is_file() { budget.record(meta.len())?; }
        if meta.is_file() && supported_document(&path) {
            scan.documents.push(FolderDocument { path, folders: folders.clone() });
        } else { scan.skipped_unsupported += 1; }
    }
    Ok(())
}

/// 文件夹导入产物（生成的目录树与待去重入库的文献批次）。
#[derive(Debug, Default)]
pub struct FolderScanResult {
    /// 对应子目录层级生成的文件夹条目。
    pub folders: Vec<FolderSnapshot>,
    /// 扫描出的文档条目。
    pub papers: Vec<PaperSnapshot>,
}

/// 递归扫描本地目录并构造旧式批量文献快照（相对目录层级）。
pub fn scan_folder(root: &Path, now: i64) -> Result<FolderScanResult, String> {
    let scan = scan_document_paths(&[root.to_path_buf()], &AtomicBool::new(false))?;
    if let Some(error) = scan.errors.into_iter().next() { return Err(error); }
    let mut result = FolderScanResult::default();
    let mut ids = HashMap::<(String, String), String>::new();
    for doc in scan.documents {
        let parent_id = snapshot_folder_id(doc.folders, now, &mut result.folders, &mut ids);
        let name = doc.path.file_name().unwrap_or_default().to_string_lossy();
        result.papers.push(build_file_paper(&doc.path, &name, &parent_id, now, result.papers.len())?);
    }
    Ok(result)
}

/// 按相对目录层级复用或创建快照并返回末级标识。
fn snapshot_folder_id(
    names: Vec<String>, now: i64, folders: &mut Vec<FolderSnapshot>,
    ids: &mut HashMap<(String, String), String>,
) -> String {
    let mut parent_id = String::new();
    for name in names.into_iter().skip(1) {
        let key = (parent_id.clone(), name.to_lowercase());
        parent_id = ids.entry(key).or_insert_with(|| {
            let id = format!("f_imp_{}", folders.len() + 1);
            folders.push(FolderSnapshot {
                id: id.clone(),
                name,
                parent_id: parent_id.clone(),
                sort_index: folders.len() as i64,
                updated_at: now,
                deleted_at: None,
            });
            id
        }).clone();
    }
    parent_id
}

/// 将单个文档构造为带 SHA-256 指纹的规范化文献。
fn build_file_paper(
    path: &Path, file_name: &str, folder_id: &str, now: i64, seq: usize,
) -> Result<PaperSnapshot, String> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(file_name);
    let id = PaperId::new(format!("p_dir_{}_{}", now, seq + 1)).expect("paper id");
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
    paper.title = stem.replace(['_', '-'], " ");
    paper.added_at = now;
    paper.updated_at = now;
    if !folder_id.is_empty() {
        paper.folder_ids.push(folder_id.to_owned());
    }
    paper.attachments.push(build_file_attachment(path, file_name, now, seq)?);
    normalize_paper(&mut paper);
    Ok(paper)
}

/// 从文件构造附件记录。
fn build_file_attachment(
    path: &Path, file_name: &str, now: i64, seq: usize,
) -> Result<AttachmentSnapshot, String> {
    let (hash, _) = sha256_file(path)?;
    let id = AttachmentId::new(format!("att_dir_{}_{}", now, seq + 1)).expect("att id");
    Ok(AttachmentSnapshot {
        id,
        kind: attachment_kind_for_file(file_name).to_owned(),
        file_name: file_name.to_owned(),
        path: path.to_string_lossy().into_owned(),
        fingerprint: hash,
        cloud_name: String::new(),
        sync_signature: String::new(),
        source_library_id: String::new(),
        zotero_key: Some(String::new()),
        cloud_hash: Some(String::new()),
        cloud_size: Some(None),
        added_at: now,
    })
}
