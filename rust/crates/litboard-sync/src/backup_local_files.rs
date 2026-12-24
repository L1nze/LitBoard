//! 同步历史使用的路径类型检查、文件版本和进程锁。

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FileStamp {
    version: FileVersion,
    #[cfg(windows)]
    identity: (u64, u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileVersion {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u64, u64, u32),
}

impl FileStamp {
    /// 记录已打开文件的版本。
    pub(super) fn read(file: &File) -> io::Result<Self> {
        let version = FileVersion::read(&file.metadata()?)?;
        #[cfg(windows)]
        {
            let info = winapi_util::file::information(file)?;
            if info.number_of_links() != 1 {
                return Err(io::Error::new(ErrorKind::InvalidData, "历史路径指向硬链接"));
            }
            Ok(Self {
                version,
                identity: (info.volume_serial_number(), info.file_index()),
            })
        }
        #[cfg(not(windows))]
        Ok(Self { version })
    }

    /// 读取核验时的文件大小。
    pub(super) fn len(self) -> u64 {
        self.version.len
    }
}

impl FileVersion {
    /// 比较大小、时间与平台文件信息。
    fn read(meta: &Metadata) -> io::Result<Self> {
        if !meta.is_file() || !plain(meta) {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "历史路径并非普通文件",
            ));
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(windows)]
        use std::os::windows::fs::MetadataExt;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            #[cfg(windows)]
            identity: (
                meta.creation_time(),
                meta.last_write_time(),
                meta.file_attributes(),
            ),
        })
    }
}

/// 排除符号链接、联接点与重解析文件。
pub(super) fn plain(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.is_file() && meta.nlink() != 1 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub(super) struct HistoryDirectory {
    pub(super) path: PathBuf,
    #[cfg(windows)]
    _handle: File,
}

/// 创建历史目录并拒绝链接目录。
pub(super) fn prepare_directory(dir: &Path) -> io::Result<HistoryDirectory> {
    fs::create_dir_all(dir)?;
    #[cfg(windows)]
    let handle = OpenOptions::new()
        .access_mode(0x80) // FILE_READ_ATTRIBUTES
        .share_mode(3) // FILE_SHARE_READ | FILE_SHARE_WRITE
        .custom_flags(0x0220_0000) // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
        .open(dir)?;
    #[cfg(windows)]
    let meta = handle.metadata()?;
    #[cfg(not(windows))]
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || !plain(&meta) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "同步历史目录是链接或非目录",
        ));
    }
    Ok(HistoryDirectory {
        path: dir.canonicalize()?,
        #[cfg(windows)]
        _handle: handle,
    })
}

/// 持有进程锁直到留档及轮换结束。
pub(super) fn lock(path: &Path) -> io::Result<File> {
    match path.symlink_metadata() {
        Ok(meta) => {
            FileVersion::read(&meta)?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => (),
        Err(err) => return Err(err),
    }
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(windows)]
    options.share_mode(3).custom_flags(0x0020_0000);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    let stamp = FileStamp::read(&file)?;
    file.lock()?;
    if stamp != FileStamp::read(&file)?
        || stamp.version != FileVersion::read(&path.symlink_metadata()?)?
    {
        return Err(io::Error::other("同步历史锁文件已变化"));
    }
    Ok(file)
}

/// 仅读取未被替换的普通文件。
pub(super) fn regular_file(path: &Path) -> io::Result<(File, FileStamp)> {
    let before = FileVersion::read(&path.symlink_metadata()?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    options.share_mode(1).custom_flags(0x0020_0000);
    let file = options.open(path)?;
    let opened = FileStamp::read(&file)?;
    if before != opened.version || before != FileVersion::read(&path.symlink_metadata()?)? {
        return Err(io::Error::other("同步历史文件已变化"));
    }
    Ok((file, opened))
}

/// 删除前再次核对路径和文件版本。
pub(super) fn remove_verified(path: &Path, expected: FileStamp) {
    if regular_file(path).is_ok_and(|(_, stamp)| stamp == expected) {
        let _ = fs::remove_file(path);
    }
}
