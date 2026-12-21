//! PDF 首次备份与同目录原子替换。

use crate::PdfDocument;
use litboard_pdf_sys::PdfBackend;
use litboard_reader_core::ReaderAnnotation;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

impl<B: PdfBackend> PdfDocument<B> {
    /// 仅写回目标附件并刷新文档指纹。
    pub fn save_attachment_annotations(
        &mut self, path: &Path, attachment: &str, primary: bool, annotations: &[ReaderAnnotation],
    ) -> Result<usize, String> {
        if attachment.is_empty() { return Err("缺少附件标识".into()); }
        let scoped: Vec<_> = annotations.iter().filter(|a| {
            a.attachment_id == attachment || (primary && a.attachment_id.is_empty())
        }).cloned().collect();
        let result = self.write_annotations(&scoped, true).map_err(|e| e.to_string())?;
        if result.written == 0 { return Ok(0); }
        let updated = Self::open_with_backend(&result.bytes, Arc::clone(&self.backend)).map_err(|e| e.to_string())?;
        if updated.page_count != self.page_count { return Err("写回后页数改变".into()); }
        replace_pdf(path, &self.source_bytes, &result.bytes).map_err(|e| e.to_string())?;
        *self = updated;
        Ok(result.written)
    }
}

/// 同目录排他创建临时文件，失败自动清理。
struct Staged(PathBuf);

impl Staged {
    /// 完整写入并同步到磁盘。
    fn write(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_file_name(format!(".litboard-{}-{seq}.tmp", std::process::id()));
        let mut file = File::create_new(&temp)?;
        let staged = Self(temp);
        file.set_permissions(fs::metadata(path)?.permissions())?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(staged)
    }
}

impl Drop for Staged {
    /// 清理未提交的临时文件。
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

/// 独占发布完整备份，永不覆盖首份。
fn backup_once(path: &Path, original: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".litbak");
    let backup = PathBuf::from(name);
    if !backup.try_exists()? {
        let staged = Staged::write(path, original)?;
        if let Err(e) = fs::hard_link(&staged.0, &backup) && e.kind() != ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let meta = backup.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 { return Err(io::Error::other("备份文件无效")); }
    Ok(())
}

/// 检查外部修改并原子替换原文件。
fn replace_pdf(path: &Path, original: &[u8], updated: &[u8]) -> io::Result<()> {
    if !path.symlink_metadata()?.is_file() || fs::read(path)? != original {
        return Err(io::Error::other("源文件已变化，请重新打开"));
    }
    backup_once(path, original)?;
    let staged = Staged::write(path, updated)?;
    if fs::read(path)? != original { return Err(io::Error::other("源文件已变化")); }
    fs::rename(&staged.0, path)
}

/// 拒绝删除共享时，替换失败必须保留原件。
#[cfg(all(test, windows))]
#[test]
fn failed_rename_keeps_original() {
    use std::os::windows::fs::OpenOptionsExt;
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("lb-rename-{}-{ns}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("sample.pdf");
    fs::write(&path, b"original").unwrap();
    let lock = File::options().read(true).share_mode(3).open(&path).unwrap();
    assert!(replace_pdf(&path, b"original", b"updated").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read(root.join("sample.pdf.litbak")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    drop(lock);
    fs::remove_dir_all(root).unwrap();
}
