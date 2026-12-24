//! BibTeX file 字段中的本地 PDF 路径提取。

use litboard_model::AttachmentSnapshot;
use litboard_types::AttachmentId;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

/// 提取绝对 PDF 路径，保留 Windows 反斜线且不读取源文件。
pub(super) fn file_attachments(raw: &str) -> Vec<AttachmentSnapshot> {
    let mut seen = HashSet::new();
    raw.split(';')
        .filter_map(|part| {
            let path = attachment_path(part)?;
            if !seen.insert(path.clone()) {
                return None;
            }
            attachment(path)
        })
        .collect()
}

/// 根据本地路径生成带稳定标识的PDF附件。
fn attachment(path: String) -> Option<AttachmentSnapshot> {
    let file_name = path.rsplit(['/', '\\']).next()?.to_owned();
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    Some(AttachmentSnapshot {
        id: AttachmentId::new(format!("att_bib_{:016x}", hash.finish()))
            .expect("bib attachment id"),
        kind: "pdf".into(),
        file_name,
        path,
        fingerprint: String::new(),
        cloud_name: String::new(),
        sync_signature: String::new(),
        source_library_id: String::new(),
        zotero_key: None,
        cloud_hash: None,
        cloud_size: None,
        added_at: 0,
    })
}

/// 从带标签的附件描述提取本地绝对PDF路径。
fn attachment_path(raw: &str) -> Option<String> {
    let raw = raw.trim().replace("\\:", ":");
    // Zotero / JabRef 允许 label:path:PDF，盘符本身也有冒号。
    for i in std::iter::once(0).chain(raw.match_indices(':').map(|(i, _)| i + 1)) {
        let mut path = raw[i..].trim();
        if path
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
        {
            path = &path[7..];
            if path.starts_with('/') && is_drive_path(&path[1..]) {
                path = &path[1..];
            }
        } else if is_remote_url(path) {
            return None;
        }
        if (path.starts_with('/') || path.starts_with("\\\\") || is_drive_path(path))
            && let Some(pdf) = pdf_path(path)
        {
            return Some(pdf);
        }
    }
    None
}

/// 识别远程协议地址，排除Windows盘符。
fn is_remote_url(path: &str) -> bool {
    path.split_once("://").is_some_and(|(scheme, _)| {
        scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    }) && !is_drive_path(path)
}

/// 截取PDF路径并规范Windows反斜线。
fn pdf_path(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    for (end, _) in lower.match_indices(".pdf") {
        let end = end + 4;
        if path[end..].trim().is_empty() || path[end..].starts_with(':') {
            let path = &path[..end];
            if is_drive_path(path) {
                return Some(path.replace("\\\\", "\\"));
            }
            if let Some(tail) = path.strip_prefix("\\\\") {
                return Some(format!(
                    "\\\\{}",
                    tail.trim_start_matches('\\').replace("\\\\", "\\")
                ));
            }
            return Some(path.to_owned());
        }
    }
    None
}

/// 识别带盘符的Windows绝对路径。
fn is_drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}
