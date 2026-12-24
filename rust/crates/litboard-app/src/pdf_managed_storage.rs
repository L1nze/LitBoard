//! 受管附件目录、SHA-256 指纹和导入自动重命名。

use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

/// 计算字节切片的小写十六进制 SHA-256 指纹。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 将文献 ID 消毒为安全的受管附件子目录名（仅保留字母数字、下划线与连字符）。
pub fn sanitize_item_dir_name(paper_id: &str) -> String {
    let clean: String = paper_id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(120).collect();
    if clean.is_empty() { "item".into() } else { clean }
}

/// 将源字节复制到 `<config_dir>/synced-attachments/items/<paper_id>/z<8位>.<ext>`。
pub fn copy_into_managed_item_dir(
    config_dir: &Path, paper_id: &str, src: &Path, bytes: &[u8], sha256: &str,
) -> Result<PathBuf, String> {
    let dir = config_dir.join("synced-attachments").join("items").join(sanitize_item_dir_name(paper_id));
    fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败：{e}"))?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    store_document_bytes(&dir, &ext, sha256, bytes)
}

/// 已有附件是受管副本且内容正确时直接复用。
pub(crate) fn is_managed_copy(config_dir: &Path, path: &Path, bytes: &[u8]) -> bool {
    let root = config_dir.join("synced-attachments").join("items");
    let Ok(canonical_root) = fs::canonicalize(&root) else { return false; };
    if !path.starts_with(&root) && !path.starts_with(&canonical_root) { return false; }
    fs::canonicalize(path).is_ok_and(|path| {
        path.starts_with(&canonical_root) && fs::read(path).is_ok_and(|existing| existing == bytes)
    })
}

/// 用已选择的源路径核实旧附件引用，避免探测或读取其他外部路径。
pub(crate) fn same_selected_path(stored: &str, selected: &Path, canonical: Option<&Path>) -> bool {
    if stored.is_empty() { return false; }
    let stored = Path::new(stored);
    path_equals(stored, selected) || canonical.is_some_and(|path| path_equals(stored, path))
}

/// 按平台路径规则比对所选源文件与旧附件路径。
fn path_equals(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        let normalize = |p: &Path| {
            let text = p.to_string_lossy().replace('/', "\\");
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
        };
        normalize(left) == normalize(right)
    }
    #[cfg(not(windows))]
    { left == right }
}

/// 用已选源字节修复旧附件路径和缺失指纹，保留附件 ID 及其他字段。
pub(crate) fn repair_managed_attachment(config_dir: &Path, paper_id: &str, src: &Path, bytes: &[u8], hash: &str, att: &mut AttachmentSnapshot) -> Result<bool, String> {
    let mut changed = false;
    if !is_managed_copy(config_dir, Path::new(&att.path), bytes) {
        let stored = copy_into_managed_item_dir(config_dir, paper_id, src, bytes, hash)
            .map_err(|e| format!("复制附件失败：{e}"))?;
        att.path = stored.to_string_lossy().into_owned();
        changed = true;
    }
    if !att.fingerprint.eq_ignore_ascii_case(hash) {
        att.fingerprint = hash.to_owned();
        changed = true;
    }
    Ok(changed)
}

/// 新文件独占创建，已存在时只复用内容相同的文件。
pub(crate) fn store_document_bytes(dir: &Path, ext: &str, hash: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    use std::io::{ErrorKind, Write};
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("无效的文件指纹".into()); }
    let suffix = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    for length in (8..=64).step_by(8) {
        let path = dir.join(format!("z{}{suffix}", &hash[..length]));
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|_| file.flush()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(format!("写入附件失败：{err}"));
                }
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
                    && fs::read(&path).is_ok_and(|old| old == bytes) { return Ok(path); }
            }
            Err(e) => return Err(format!("创建附件失败：{e}")),
        }
    }
    Err("附件目录存在同名冲突文件".into())
}

/// 若启用导入自动重命名，则按模板在原目录安全重命名指定 PDF 附件。
pub(crate) fn apply_auto_rename_if_enabled(paper: &mut PaperSnapshot, att_id: &str, template: &str) {
    let Some(pos) = paper.attachments.iter().position(|a| a.id.as_str() == att_id && a.kind == "pdf") else { return };
    let old_path = PathBuf::from(&paper.attachments[pos].path);
    let Some(parent) = old_path.parent().filter(|_| old_path.is_file()) else { return };
    let Some(target) = rename_target(parent, &render_safe_pdf_stem(paper, template), &old_path) else { return };
    if target != old_path && fs::rename(&old_path, &target).is_ok() {
        paper.attachments[pos].path = target.to_string_lossy().into_owned();
        if let Some(name) = target.file_name().and_then(|n| n.to_str()) {
            paper.attachments[pos].file_name = name.to_owned();
        }
    }
}

/// 使用姓氏，兼容西文倒序姓名和中文姓名。
fn family(name: &str) -> &str {
    name.split_once(',').map(|(surname, _)| surname.trim())
        .or_else(|| name.split_whitespace().last()).unwrap_or_default()
}

/// 展开旧版六个文件名占位符，保留未知字段。
pub(crate) fn render_safe_pdf_stem(paper: &PaperSnapshot, template: &str) -> String {
    let template = if template.trim().is_empty() { "{author} - {year} - {title}" } else { template };
    let names = paper.authors.iter().take(3).map(|a| family(a)).collect::<Vec<_>>();
    let first = names.first().copied().filter(|n| !n.is_empty()).unwrap_or("anon");
    let mut authors = if names.is_empty() { first.to_owned() } else { names.join(", ") };
    if paper.authors.len() > 3 { authors.push_str(" et al."); }
    let year = paper.year.map(|y| y.to_string()).unwrap_or_else(|| "nodate".into());
    let mut out = String::new();
    for part in template.split_inclusive('}') {
        let Some((prefix, key)) = part.rsplit_once('{') else { out.push_str(part); continue };
        let value = match key {
            "author}" => first, "authors3}" => &authors, "year}" => &year,
            "title}" if paper.title.is_empty() => "untitled",
            "title}" => &paper.title, "venue}" => &paper.venue, "citekey}" => &paper.key,
            _ => { out.push_str(part); continue; }
        };
        out.push_str(prefix);
        out.push_str(value);
    }
    clean_stem(&out)
}

/// 清理文件名，限制 Windows 文件名长度。
fn clean_stem(value: &str) -> String {
    let cleaned: String = value.chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut units = 0;
    let short: String = normalized.chars().take_while(|c| { units += c.len_utf16(); units <= 120 }).collect();
    let stem = short.trim_end_matches([' ', '.']);
    if stem.is_empty() { "paper".into() } else { stem.to_owned() }
}

/// 重名依次加序号，耗尽时放弃而不覆盖文件。
pub(crate) fn rename_target(dir: &Path, stem: &str, current: &Path) -> Option<PathBuf> {
    (1..=9999).map(|n| pdf_target(dir, stem, n))
        .find(|p| p == current || matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound))
}

/// 同名附件从第二份开始标序号。
pub(crate) fn pdf_target(dir: &Path, stem: &str, n: usize) -> PathBuf {
    if n == 1 { dir.join(format!("{stem}.pdf")) } else { dir.join(format!("{stem} ({n}).pdf")) }
}
