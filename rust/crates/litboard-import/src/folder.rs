//! 文件夹递归扫描导入（一次建立全库查重索引并合并挂载附件）。

use litboard_assets::sha256_file;
use litboard_model::{
    AttachmentSnapshot, FolderSnapshot, PaperSnapshot, attachment_kind_for_file, normalize_paper,
};
use litboard_types::{AttachmentId, PaperId};
use std::fs;
use std::path::Path;

/// 文件夹导入产物（生成的目录树与待去重入库的文献批次）。
#[derive(Debug, Default)]
pub struct FolderScanResult {
    /// 对应子目录层级生成的文件夹条目。
    pub folders: Vec<FolderSnapshot>,
    /// 扫描出的 PDF / EPUB 文献条目。
    pub papers: Vec<PaperSnapshot>,
}

/// 递归扫描本地目录中的 PDF/EPUB 文件并构造单批导入结果。
pub fn scan_folder(root: &Path, now: i64) -> Result<FolderScanResult, String> {
    if !root.is_dir() {
        return Err(format!("not a directory: {}", root.display()));
    }
    let mut result = FolderScanResult::default();
    walk_dir(root, "", now, &mut result)?;
    Ok(result)
}

/// 递归遍历单层目录，按子目录生成文件夹节点。
fn walk_dir(dir: &Path, parent_folder_id: &str, now: i64, out: &mut FolderScanResult) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            let fid = format!("f_imp_{}", out.folders.len() + 1);
            out.folders.push(FolderSnapshot {
                id: fid.clone(), name, parent_id: parent_folder_id.to_owned(),
                sort_index: out.folders.len() as i64, updated_at: now, deleted_at: None,
            });
            walk_dir(&path, &fid, now, out)?;
        } else if matches!(attachment_kind_for_file(&name), "pdf" | "epub") {
            out.papers.push(build_file_paper(&path, &name, parent_folder_id, now, out.papers.len())?);
        }
    }
    Ok(())
}

/// 将单个 PDF/EPUB 文件构造为带 SHA-256 指纹的规范化文献。
fn build_file_paper(path: &Path, file_name: &str, folder_id: &str, now: i64, seq: usize) -> Result<PaperSnapshot, String> {
    let (hash, _) = sha256_file(path)?;
    let kind = attachment_kind_for_file(file_name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(file_name);
    let id = PaperId::new(format!("p_dir_{}_{}", now, seq + 1)).expect("paper id");
    let att_id = AttachmentId::new(format!("att_dir_{}_{}", now, seq + 1)).expect("att id");
    let mut paper: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
    paper.title = stem.replace(['_', '-'], " ");
    paper.added_at = now;
    paper.updated_at = now;
    if !folder_id.is_empty() {
        paper.folder_ids.push(folder_id.to_owned());
    }
    paper.attachments.push(AttachmentSnapshot {
        id: att_id, kind: kind.to_owned(), file_name: file_name.to_owned(),
        path: path.to_string_lossy().into_owned(), fingerprint: hash, cloud_name: String::new(),
        sync_signature: String::new(), source_library_id: String::new(), zotero_key: Some(String::new()),
        cloud_hash: Some(String::new()), cloud_size: Some(None), added_at: now,
    });
    normalize_paper(&mut paper);
    Ok(paper)
}
