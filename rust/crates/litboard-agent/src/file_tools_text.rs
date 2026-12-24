//! 读取限量 UTF-8 文本，校验修订并原子发布完整文件。

use super::paths::{Target, display_path, safe_type};
use super::{invalid, optional};
use crate::AgentError;
use litboard_reader_pdf::sha256_hex;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const MAX_BYTES: u64 = 1 << 20;
pub(super) static WRITE_LOCK: Mutex<()> = Mutex::new(());
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
const PAGE_CHARS: usize = 1800;

/// 按 Unicode 字符偏移读取文本页。
pub(super) fn read(path: &Path, offset: usize) -> Result<Value, AgentError> {
    let text = load(path)?;
    let chunk: String = text.chars().skip(offset).take(PAGE_CHARS).collect();
    let end = offset + chunk.chars().count();
    let next = (end < text.chars().count()).then_some(end);
    Ok(json!({
        "ok": true, "path": display_path(path), "text": chunk, "offset": offset,
        "nextOffset": next, "truncated": next.is_some(), "revision": revision(&text),
    }))
}

/// 限量读取普通 UTF-8 文件。
pub(super) fn load(path: &Path) -> Result<String, AgentError> {
    let target = Target::inspect(path)?;
    let before = target.metadata.filter(|m| m.is_file() && m.len() <= MAX_BYTES)
        .ok_or_else(|| invalid("只支持 1 MiB 以内的普通 UTF-8 文本文件"))?;
    let file = open_read(path)?;
    let opened = file.metadata()?;
    if !safe_type(&opened) || !opened.is_file() || opened.len() != before.len()
        || opened.modified()? != before.modified()? {
        return Err(invalid("文件已变更，请重新读取"));
    }
    let mut text = String::new();
    (&file).take(MAX_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 != before.len() || file.metadata()?.modified()? != opened.modified()? {
        return Err(invalid("文件已变更，请重新读取"));
    }
    check_text(&text)?;
    Ok(text)
}

/// 以只读方式打开并拒绝末段重解析。
fn open_read(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    options.open(path)
}

/// 校验文本大小并排除二进制控制符。
pub(super) fn check_text(text: &str) -> Result<(), AgentError> {
    if text.len() as u64 > MAX_BYTES
        || text.bytes().any(|c| matches!(c, 0..=8 | 11 | 12 | 14..=31 | 127))
    {
        return Err(invalid("需要 1 MiB 以内的 UTF-8 文本"));
    }
    Ok(())
}

/// 生成与原始字节绑定的修订号。
fn revision(text: &str) -> String { sha256_hex(text.as_bytes()) }

/// 校验修订、暂存文本并原子发布。
pub(super) fn edit(target: &Target, args: &Value, new_text: &str) -> Result<Value, AgentError> {
    let path = &target.path;
    let before = target.exists().then(|| load(path)).transpose()?;
    let after = match &before {
        Some(old) => replace(old, args, new_text)?,
        None if args.get("revision").is_some() || args.get("oldText").is_some() => {
            return Err(invalid("原文件已不存在，请重新读取"));
        }
        None => new_text.to_owned(),
    };
    check_text(&after)?;
    let (temp, mut file) = stage(path)?;
    file.write_all(after.as_bytes())?;
    if let Some(meta) = &target.metadata { file.set_permissions(meta.permissions())?; }
    file.sync_all()?;
    drop(file);
    publish(&temp.0, path, before.as_deref())?;
    Ok(json!({
        "ok": true, "path": display_path(path), "revision": revision(&after),
        "created": before.is_none(), "link": markdown_link(path),
    }))
}

/// 精确替换唯一匹配的现有片段。
fn replace(current: &str, args: &Value, new_text: &str) -> Result<String, AgentError> {
    if optional(args, "revision")? != Some(revision(current).as_str()) {
        return Err(invalid("文件修订号已失效，请重新读取"));
    }
    let old = optional(args, "oldText")?.ok_or_else(|| invalid("修改需提供 oldText"))?;
    if old.is_empty() && current.is_empty() { return Ok(new_text.into()); }
    let index = current.find(old).filter(|_| !old.is_empty())
        .ok_or_else(|| invalid("旧文本必须精确且唯一"))?;
    let after_first = index + current[index..].chars().next().map_or(0, char::len_utf8);
    if current[after_first..].contains(old) { return Err(invalid("旧文本必须精确且唯一")); }
    let mut edited = current.to_owned();
    edited.replace_range(index..index + old.len(), new_text);
    Ok(edited)
}

struct StagedFile(PathBuf);

impl Drop for StagedFile {
    /// 清理本次暂存文件。
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

/// 在目标目录独占创建新暂存文件。
fn stage(target: &Path) -> Result<(StagedFile, File), AgentError> {
    let dir = target.parent().ok_or_else(|| invalid("目标缺少上级目录"))?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    loop {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(".litboard-{}-{n}.tmp", std::process::id()));
        match options.open(&temp) {
            Ok(file) => return Ok((StagedFile(temp), file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
}

/// 发布前复核现有文件或独占发布新文件。
fn publish(temp: &Path, path: &Path, before: Option<&str>) -> Result<(), AgentError> {
    if let Some(before) = before {
        replace_checked(path, before, || fs::rename(temp, path))?;
    } else {
        Target::inspect(path)?;
        fs::hard_link(temp, path)?;
    }
    Ok(())
}

/// 短暂占用时重试，每次重新核对原文及路径。
fn replace_checked(path: &Path, before: &str, mut rename: impl FnMut() -> std::io::Result<()>) -> Result<(), AgentError> {
    for wait in [0, 10, 25, 50, 100, 200] {
        if wait > 0 { std::thread::sleep(std::time::Duration::from_millis(wait)); }
        if load(path)? != before { return Err(invalid("文件已变更，请重新读取")); }
        match rename() {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && wait < 200 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(invalid("文件正被占用，请稍后重试"))
}

/// 生成可复制的 Markdown 文件链接。
fn markdown_link(path: &Path) -> String {
    let normalized = display_path(path).replace('\\', "/");
    let prefix = if normalized.starts_with('/') { "file://" } else { "file:///" };
    let mut url = prefix.to_owned();
    for byte in normalized.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            url.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(url, "%{byte:02X}");
        }
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("文件").replace(['[', ']'], "");
    format!("[{name}]({url})")
}

/// 模拟短暂占用，验证重试不覆盖并发修改。
#[cfg(all(test, windows))]
#[test]
fn sharing_retry_rechecks_the_original() {
    let dir = std::env::temp_dir();
    let (path, mut file) = stage(&dir.join("placeholder.txt")).unwrap();
    file.write_all(b"original").unwrap();
    drop(file);
    let mut calls = 0;
    replace_checked(&path.0, "original", || {
        calls += 1;
        if calls == 1 { return Err(std::io::Error::from_raw_os_error(5)); }
        Ok(())
    }).unwrap();
    assert_eq!(calls, 2);
    let result = replace_checked(&path.0, "original", || {
        fs::write(&path.0, b"another edit")?;
        Err(std::io::Error::from_raw_os_error(32))
    });
    assert!(matches!(result, Err(AgentError::InvalidInput(_))));
    assert_eq!(fs::read(&path.0).unwrap(), b"another edit");
}
