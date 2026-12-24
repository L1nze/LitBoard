//! Zotero 笔记图片及截图资源的本地路径转换。
use super::*;
use base64::Engine;
use litboard_model::{NoteAssetSnapshot, NoteSnapshot};
use std::fs;

/// 按向导选项导入独立笔记及其图片。
pub(super) fn import_topic_notes(ws: &mut WorkspaceSnapshot, (source, raw): (&str, &[litboard_integrations::ZoteroRawNote]),
    (source_dir, root): (&Path, Option<&Path>), enabled: bool, now: i64, writes: &mut AssetWrites, issues: &mut Vec<ZoteroIssue>) -> usize {
    if !enabled {
        for note in raw { issues.push(ZoteroIssue::new("skipped", "note", &note.zotero_key, "", "用户未选择导入笔记")); }
        return 0;
    }
    let added = litboard_integrations::zotero_merge::merge_zotero_topic_notes(ws, source, raw, now);
    for note in raw {
        if let Some(target) = ws.notes.iter_mut().find(|n| n.deleted_at.is_none() && n.source_library_id.as_deref() == Some(source) && n.zotero_key.as_deref() == Some(&note.zotero_key)) {
            import_note_images(target, note, source_dir, root, writes, issues);
        }
    }
    added
}

/// 仅处理未编辑的源笔记，保留原始HTML。
pub(super) fn import_note_images(note: &mut NoteSnapshot, raw: &litboard_integrations::ZoteroRawNote,
    source: &Path, root: Option<&Path>, writes: &mut AssetWrites, issues: &mut Vec<ZoteroIssue>) {
    if raw.markdown { return; }
    if let Some(root) = root { upgrade_images(note, source, root, writes); }
    if note.content != raw.content || note.assets.as_ref().is_some_and(|a| !a.is_empty()) { return; }
    let mut content = raw.content.clone();
    let mut paths = Vec::new();
    let mut failed = false;
    for tag in raw.content.split('<').filter(|tag| tag.get(..3).is_some_and(|t| t.eq_ignore_ascii_case("img"))) {
        let src = attr(tag, "src").unwrap_or_default();
        if src.starts_with("https://") || src.starts_with("http://") { continue; }
        let result = image_source(source, &raw.zotero_key, attr(tag, "data-attachment-key"), src);
        match result.and_then(|(name, path, bytes)| store_image(note, root, writes, name, path, bytes)) {
            Ok(asset) => {
                let link = asset_link(root, &asset.path);
                if src.is_empty() { content = content.replace(&format!("<{tag}"), &format!("<img src=\"{link}\"{}", &tag[3..])); }
                else { content = replace_src(&content, src, &link); }
                if !paths.contains(&asset) { paths.push(asset); }
            }
            Err(e) => { failed = true; issues.push(ZoteroIssue::new("unconverted", "note-image", &raw.zotero_key, "", format!("源 HTML 图片：{e}"))); }
        }
    }
    note.content = content;
    if !paths.is_empty() { note.assets = Some(paths); }
    if !failed && !raw.content.contains("data-citation") && !raw.content.contains("<table") {
        issues.retain(|i| !(i.entity == "note" && i.key == raw.zotero_key && i.category == "unconverted" && i.detail.contains("源 HTML")));
    }
}

/// 获取受管资源的便携相对路径。
fn asset_link(root: Option<&Path>, path: &str) -> String {
    let link = root.and_then(|r| r.canonicalize().ok()).and_then(|r| Path::new(path).strip_prefix(r).ok().map(Path::to_path_buf))
        .map_or_else(|| path.to_owned(), |p| p.to_string_lossy().replace('\\', "/"));
    link.replace('&', "&amp;").replace('"', "&quot;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 重写精确的图片引用。
fn replace_src(content: &str, src: &str, link: &str) -> String {
    content.replace(&format!("src=\"{src}\""), &format!("src=\"{link}\""))
        .replace(&format!("src='{src}'"), &format!("src='{link}'"))
}

/// 将历史外部笔记图片升级为受管副本。
fn upgrade_images(note: &mut NoteSnapshot, source: &Path, root: &Path, writes: &mut AssetWrites) {
    let Ok(source) = source.canonicalize() else { return };
    let Some(assets) = note.assets.as_mut() else { return };
    for asset in assets {
        let Ok(path) = Path::new(&asset.path).canonicalize() else { continue };
        if !path.starts_with(source.join("storage")) { continue; }
        let Ok(bytes) = fs::read(&path) else { continue };
        if !asset.cloud_hash.is_empty() && crate::pdf_direct_import::sha256_hex(&bytes) != asset.cloud_hash { continue; }
        let dir = Path::new("note-assets").join(crate::pdf_direct_import::sanitize_item_dir_name(&note.id));
        let Ok(target) = writes.store_bytes(root, &dir, &asset.file_name, &bytes) else { continue };
        let target = target.to_string_lossy().into_owned();
        note.content = replace_src(&note.content, &asset_link(None, &asset.path), &asset_link(Some(root), &target));
        asset.file_name = Path::new(&target).file_name().and_then(|v| v.to_str()).unwrap_or(&asset.file_name).to_owned();
        asset.path = target;
    }
}

/// 提取带引号的HTML图片属性。
fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let tag = tag.split('>').next()?;
    let lower = tag.to_ascii_lowercase();
    let needle = format!(" {key}");
    let start = lower.find(&needle)? + needle.len();
    let value = tag.get(start..)?.trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next()?;
    if quote != '"' && quote != '\'' { return None; }
    value.get(1..)?.split(quote).next()
}

/// 解析内嵌图片或源库目录内的图片文件。
fn image_source(root: &Path, note_key: &str, attachment_key: Option<&str>, src: &str) -> Result<(String, Option<PathBuf>, Vec<u8>), String> {
    if let Some((mime, data)) = src.strip_prefix("data:image/").and_then(|s| s.split_once(";base64,")) {
        let ext = match mime { "png" => "png", "jpeg" => "jpg", "gif" => "gif", "webp" => "webp", _ => return Err("图片类型不支持".into()) };
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "图片编码无效")?;
        return Ok((format!("image.{ext}"), None, bytes));
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let relative = src.strip_prefix("storage:").unwrap_or(src);
    let candidate = root.join("storage").join(note_key).join(relative);
    let path = candidate.canonicalize().ok().or_else(|| attachment_key.and_then(|k| find_embedded(&root, k)));
    let path = path.filter(|p| p.starts_with(root.join("storage")) && p.is_file()).ok_or("源图片不存在或超出 Zotero 存储目录")?;
    let name = path.file_name().and_then(|v| v.to_str()).ok_or("源文件名无效")?.to_owned();
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    Ok((name, Some(path), bytes))
}

/// 根据内嵌附件键确定唯一图片文件。
fn find_embedded(root: &Path, key: &str) -> Option<PathBuf> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
    let dir = root.join("storage").join(key);
    let files: Vec<_> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| {
        p.is_file() && p.extension().and_then(|v| v.to_str()).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
    }).collect();
    if files.len() != 1 { return None; }
    files[0].canonicalize().ok()
}

/// 写入图片并登记原始路径或受管资源。
fn store_image(note: &NoteSnapshot, root: Option<&Path>, writes: &mut AssetWrites, name: String, path: Option<PathBuf>, bytes: Vec<u8>) -> Result<NoteAssetSnapshot, String> {
    let path = if let Some(root) = root {
        let dir = Path::new("note-assets").join(crate::pdf_direct_import::sanitize_item_dir_name(&note.id));
        writes.store_bytes(root, &dir, &name, &bytes)?
    } else { path.ok_or("内嵌图片仍保留在源 HTML")? };
    let file_name = path.file_name().and_then(|v| v.to_str()).unwrap_or(&name).to_owned();
    Ok(NoteAssetSnapshot { file_name, path: path.to_string_lossy().into_owned(), cloud_name: String::new(), cloud_hash: String::new(), cloud_size: None, added_at: note.created_at })
}
