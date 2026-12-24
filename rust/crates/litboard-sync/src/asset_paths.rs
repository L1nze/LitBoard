//! 云端对象名与本机附件缓存路径。

use super::*;

/// 消毒本地路径单段名称。
pub(crate) fn sanitize_seg(raw: &str) -> String {
    raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// 提取合法小写扩展名。
pub(super) fn file_extension(name: &str, fallback: &str) -> String {
    Path::new(name).extension().and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 12 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or_else(|| fallback.to_owned(), |e| format!(".{}", e.to_ascii_lowercase()))
}

/// 消毒附件落盘叶文件名。
pub(super) fn safe_file_name(raw: &str, cloud: &str, default_cloud: &str) -> String {
    let pick = if !raw.trim().is_empty() { raw } else if !cloud.is_empty() { cloud } else { default_cloud };
    let leaf = pick.replace('\\', "/").rsplit('/').next().unwrap_or("attachment.bin").to_owned();
    let clean: String = leaf.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() { return "attachment.bin".into(); }
    if windows_reserved_name(clean) { format!("_{clean}") } else { clean.to_owned() }
}

/// 判断文件主名是否为Windows保留设备名。
fn windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// 按原名和内容生成独立版本对象名。
pub(super) fn version_object_name(name: &str, hash: &str, index: usize) -> String {
    let extension = file_extension(name, ".bin");
    let suffix = if index == 0 { String::new() } else { format!("-{index}") };
    format!("versions/{}/{hash}{suffix}{extension}", sha256_hex(name.as_bytes()))
}

/// 保留已有但内容不同的本机缓存，选择独立的新版本文件。
pub(crate) fn new_cache_path(target: &Path, hash: &str) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    let stem = target.file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
    let ext = file_extension(&target.to_string_lossy(), "");
    for index in 0.. {
        let suffix = if index == 0 { String::new() } else { format!("-{index}") };
        let path = parent.join(format!("{stem}-{hash}{suffix}{ext}"));
        if !path.exists() { return path; }
    }
    unreachable!()
}
