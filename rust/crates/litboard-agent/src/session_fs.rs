//! 会话文件原子写入（`temp + rename` + `.bak` 备份回退）与安全路径校验。

use crate::error::AgentError;
use serde::de::DeserializeOwned;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 构造主文件对应的 `.bak` 备份路径。
pub fn backup_path_for(file: &Path) -> PathBuf {
    let mut os = file.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// 原子写文本文件：先写临时文件，更新 `.bak` 备份后再 rename 替换，失败时回退副本并读回校验。
pub fn atomic_write_text(file: &Path, content: &str) -> Result<(), AgentError> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut temp_os = file.as_os_str().to_os_string();
    temp_os.push(format!(".tmp-{seq}"));
    let temp = PathBuf::from(temp_os);
    fs::write(&temp, content.as_bytes())?;
    let bak = backup_path_for(file);
    if file.exists() {
        let _ = fs::copy(file, &bak);
    }
    let rename_result = replace_file(&temp, file, content, &bak);
    let _ = fs::remove_file(&temp);
    rename_result
}

/// 尝试将临时文件原子重命名到目标；Windows 下锁冲突时走 copy + 读回校验兜底。
fn replace_file(temp: &Path, target: &Path, expected: &str, bak: &Path) -> Result<(), AgentError> {
    if fs::rename(temp, target).is_ok() {
        return Ok(());
    }
    // Windows 下目标已存在时 `fs::rename` 可能返回错误，先试覆盖拷贝并校验内容一致。
    if fs::copy(temp, target).is_ok() {
        let written = fs::read_to_string(target)?;
        if written == expected {
            return Ok(());
        }
        if bak.exists() {
            let _ = fs::copy(bak, target);
        }
        return Err(AgentError::PersistenceFailed("写入后内容校验不一致，已尝试回退 .bak".to_string()));
    }
    Err(AgentError::PersistenceFailed(format!("无法原子替换文件：{}", target.display())))
}

/// 读取 JSON 文件：主文件缺失或损坏时自动回退到 `.bak` 副本。
pub fn read_json_with_backup<T: DeserializeOwned>(file: &Path) -> Result<T, AgentError> {
    if let Ok(raw) = fs::read_to_string(file)
        && let Ok(parsed) = serde_json::from_str::<T>(&raw)
    {
        return Ok(parsed);
    }
    let bak = backup_path_for(file);
    let raw_bak = fs::read_to_string(&bak).map_err(|e| {
        AgentError::PersistenceFailed(format!("主文件与 .bak 均无法读取（{}）：{e}", file.display()))
    })?;
    serde_json::from_str::<T>(&raw_bak).map_err(|e| {
        AgentError::PersistenceFailed(format!("主文件与 .bak 均损坏（{}）：{e}", file.display()))
    })
}

/// 校验并解析会话内附件相对路径（强制位于 `附件/` 目录内，严禁 `..` 或绝对路径穿越）。
pub fn resolve_safe_attachment_path(session_dir: &Path, rel_path: &str) -> Result<PathBuf, AgentError> {
    let trimmed = rel_path.trim().replace('\\', "/");
    let file_part = trimmed.strip_prefix("附件/").unwrap_or(&trimmed);
    if file_part.is_empty() || file_part.contains(['/', ':', '\0']) || file_part.contains("..") {
        return Err(AgentError::InvalidInput(format!("非法附件相对路径：{rel_path}")));
    }
    let candidate = Path::new(file_part);
    if candidate.is_absolute()
        || candidate.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(AgentError::InvalidInput(format!("非法附件文件名：{rel_path}")));
    }
    let directory = session_dir.join("附件");
    let target = directory.join(candidate);
    reject_attachment_link(&directory)?;
    reject_attachment_link(&target)?;
    Ok(target)
}

/// 附件目录与文件均不允许重解析点或符号链接。
fn reject_attachment_link(path: &Path) -> Result<(), AgentError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(AgentError::InvalidInput("附件路径含重解析点".into()));
        }
    }
    if metadata.file_type().is_symlink() {
        return Err(AgentError::InvalidInput("附件路径含符号链接".into()));
    }
    Ok(())
}

/// 拆分并消毒附件主干与合法扩展名。
pub(crate) fn split_safe_filename(raw_name: &str) -> (String, String) {
    let base = Path::new(raw_name).file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let (stem_raw, ext_raw) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()) => {
            (s, format!(".{e}"))
        }
        _ => (base, String::new()),
    };
    (crate::session_types::sanitize_file_stem(stem_raw, 60), ext_raw)
}

/// 在 `附件/` 目录中为重名文件生成碰撞后缀。
pub(crate) fn reserve_unique_filename(att_dir: &Path, stem: &str, ext: &str) -> String {
    let first = format!("{stem}{ext}");
    if !att_dir.join(&first).exists() {
        return first;
    }
    for n in 2..10_000 {
        let candidate = format!("{stem} {n}{ext}");
        if !att_dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{stem} 9999{ext}")
}

/// 拒绝越界、目录链接和错配的会话。
pub(crate) fn checked_session_dir(root: &Path, entry: &crate::SessionIndexEntry) -> Result<PathBuf, AgentError> {
    let path = checked_session_path(root, entry)?;
    let doc: crate::SessionDocument = read_json_with_backup(&path.join("session.json"))?;
    if doc.id != entry.id { return Err(AgentError::InvalidInput("会话目录与索引不符".into())); }
    Ok(path)
}

/// 检查会话路径后由调用方验证内容。
pub(crate) fn checked_session_path(root: &Path, entry: &crate::SessionIndexEntry) -> Result<PathBuf, AgentError> {
    let rel = Path::new(&entry.dir);
    let mut parts = rel.components();
    let invalid = || AgentError::InvalidInput("会话目录与索引不符".into());
    let (Some(Component::Normal(date)), Some(Component::Normal(_)), None) =
        (parts.next(), parts.next(), parts.next()) else { return Err(invalid()); };
    let date = date.to_str().ok_or_else(invalid)?;
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) { return Err(invalid()); }
    let path = root.join(rel);
    if root.join(date).canonicalize()? != root.join(date) || path.canonicalize()? != path {
        return Err(invalid());
    }
    let file = path.join("session.json");
    reject_attachment_link(&file)?;
    reject_attachment_link(&backup_path_for(&file))?;
    Ok(path)
}

/// 生成不会覆盖旧会话的本地回收站路径。
fn recycle_path(root: &Path, src: &Path) -> Result<PathBuf, AgentError> {
    let trash = root.join("回收站");
    fs::create_dir_all(&trash)?;
    if trash.canonicalize()? != trash {
        return Err(AgentError::InvalidInput("回收站路径无效".into()));
    }
    let name = src.file_name().ok_or_else(|| AgentError::InvalidInput("缺少会话名".into()))?;
    let mut name = name.to_os_string();
    name.push(format!(" - {}", crate::session_types::generate_session_id()));
    let dst = trash.join(name);
    if dst.try_exists()? { return Err(AgentError::PersistenceFailed("回收站目录重名".into())); }
    Ok(dst)
}

/// 预检整批路径，移动成功后再提交索引。
pub(crate) fn recycle_sessions(
    root: &Path, index: &mut crate::SessionIndex, session_ids: &[String],
    save: impl FnOnce(&crate::SessionIndex) -> Result<(), AgentError>,
) -> Result<usize, AgentError> {
    let root = root.canonicalize()?;
    let mut moves = Vec::new();
    for entry in index.sessions.iter().filter(|e| session_ids.contains(&e.id)) {
        let src = checked_session_dir(&root, entry)?;
        let dst = recycle_path(&root, &src)?;
        moves.push((src, dst));
    }
    if moves.is_empty() { return Ok(0); }
    index.sessions.retain(|e| !session_ids.contains(&e.id));
    let mut moved = 0;
    let result = moves.iter().try_for_each(|(src, dst)| {
        fs::rename(src, dst)?;
        moved += 1;
        Ok::<_, AgentError>(())
    }).and_then(|()| save(index));
    if let Err(err) = result {
        for (src, dst) in moves[..moved].iter().rev() { fs::rename(dst, src)?; }
        return Err(err);
    }
    Ok(moved)
}
