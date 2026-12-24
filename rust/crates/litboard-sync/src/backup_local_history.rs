//! 本地同步历史的独占发布、碰撞留档与核验轮换。

use crate::SyncError;
use crate::envelope::{SyncEnvelope, fnv1a_128_hex, is_supported_sync_version};
use crate::snapshot_zip::sha256_hex;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use tempfile::Builder;

#[path = "backup_local_files.rs"]
mod files;
use files::{FileStamp, prepare_directory, regular_file};

const KEEP: usize = 20;
const LOCK_NAME: &str = ".litboard-history.lock";
const MAX_ROTATION_BYTES: u64 = 128 << 20;

/// 留档成功后才允许覆盖云端。
pub(super) fn archive_local_history(dir: &Path, envelope: &SyncEnvelope) -> Result<(), SyncError> {
    if !is_supported_sync_version(envelope.sync_version) {
        return Err(SyncError::UnsupportedVersion(
            envelope.sync_version.unwrap_or_default(),
        ));
    }
    let bytes = serde_json::to_vec_pretty(envelope)
        .map_err(|err| SyncError::InvalidPayload(err.to_string()))?;
    let archive = || -> io::Result<()> {
        let root = prepare_directory(dir)?;
        let _lock = files::lock(&root.path.join(LOCK_NAME))?;
        let (current, original) = establish_archive(&root.path, &bytes)?;
        prune(&root.path, &current, original.as_deref());
        Ok(())
    };
    archive().map_err(|err| SyncError::Storage(format!("无法留存本地同步历史：{err}")))
}

/// 主名称冲突时按完整摘要另存。
fn establish_archive(dir: &Path, bytes: &[u8]) -> io::Result<(PathBuf, Option<PathBuf>)> {
    let digest = fnv1a_128_hex(bytes);
    let primary = dir.join(format!("library-{}.json", &digest[..16]));
    if reuse_or_publish(&primary, dir, bytes)? {
        return Ok((primary, None));
    }
    let alternate = dir.join(format!("library-recovery-{}.json", sha256_hex(bytes)));
    if reuse_or_publish(&alternate, dir, bytes)? {
        return Ok((alternate, Some(primary)));
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "本地历史的主文件名和恢复文件名均被占用",
    ))
}

/// 逐块核对同名文件，缺失时独占发布。
fn reuse_or_publish(target: &Path, dir: &Path, bytes: &[u8]) -> io::Result<bool> {
    match regular_file(target) {
        Ok((file, stamp)) => return Ok(matches_bytes(file, stamp, bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => (),
        Err(_) => return Ok(false),
    }
    let mut stage = Builder::new()
        .prefix(".litboard-history-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    match stage.persist_noclobber(target) {
        Ok(_) => {
            #[cfg(unix)]
            File::open(dir)?.sync_all()?;
            Ok(true)
        }
        Err(err)
            if err.error.kind() == ErrorKind::AlreadyExists
                || target.symlink_metadata().is_ok() =>
        {
            Ok(regular_file(target).is_ok_and(|(file, stamp)| matches_bytes(file, stamp, bytes)))
        }
        Err(err) => Err(err.error),
    }
}

/// 逐块核对完整内容与文件状态。
fn matches_bytes(mut file: File, stamp: FileStamp, bytes: &[u8]) -> bool {
    if stamp.len() != bytes.len() as u64 {
        return false;
    }
    let mut buffer = [0; 16 * 1024];
    bytes.chunks(buffer.len()).all(|chunk| {
        let part = &mut buffer[..chunk.len()];
        file.read_exact(part).is_ok() && part == chunk
    }) && FileStamp::read(&file).ok() == Some(stamp)
}

struct Verified {
    dir: PathBuf,
    entries: BTreeMap<PathBuf, FileStamp>,
}

/// 保留当前档与其余最新的十九份。
fn prune(dir: &Path, current: &Path, original: Option<&Path>) {
    static VERIFIED: Mutex<Option<Verified>> = Mutex::new(None);
    let Some(candidates) = candidates(dir, current) else {
        return;
    };
    let Ok((_, stamp)) = regular_file(current) else {
        return;
    };
    let Ok(mut state) = VERIFIED.lock() else {
        return;
    };
    let mut previous = state
        .take()
        .filter(|cache| cache.dir == dir)
        .unwrap_or_else(|| Verified {
            dir: dir.to_owned(),
            entries: BTreeMap::new(),
        });
    previous.entries.insert(current.to_owned(), stamp);
    *state = Some(if candidates.len() < KEEP {
        previous
            .entries
            .retain(|path, _| path == current || candidates.iter().any(|(entry, _)| entry == path));
        previous
    } else {
        let entries = retained_archives(current, stamp, original);
        rotate(previous, candidates, entries, original)
    });
}

/// 只轮换超过留存额的有效档案。
fn rotate(
    previous: Verified,
    mut candidates: Vec<(PathBuf, SystemTime)>,
    mut entries: BTreeMap<PathBuf, FileStamp>,
    original: Option<&Path>,
) -> Verified {
    candidates.sort_unstable_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    for (path, _) in candidates
        .into_iter()
        .filter(|(path, _)| original != Some(path.as_path()))
    {
        let Ok((file, stamp)) = regular_file(&path) else {
            continue;
        };
        let retain = entries.len() < KEEP;
        let prior_match = retain && previous.entries.get(&path) == Some(&stamp);
        if prior_match || verify(file, stamp, &path) {
            if retain {
                entries.insert(path, stamp);
            } else {
                files::remove_verified(&path, stamp);
            }
        }
    }
    Verified {
        dir: previous.dir,
        entries,
    }
}

/// 保护当前档以及同名冲突的原件。
fn retained_archives(
    current: &Path,
    stamp: FileStamp,
    original: Option<&Path>,
) -> BTreeMap<PathBuf, FileStamp> {
    let mut entries = BTreeMap::from([(current.to_owned(), stamp)]);
    if let Some(path) = original
        && let Ok((file, stamp)) = regular_file(path)
        && verify(file, stamp, path)
    {
        entries.insert(path.to_owned(), stamp);
    }
    entries
}

/// 筛出符合本机历史命名的普通文件。
fn candidates(dir: &Path, current: &Path) -> Option<Vec<(PathBuf, SystemTime)>> {
    let mut result = Vec::new();
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        if path == current || archive_digest(&path).is_none() || !entry.file_type().ok()?.is_file()
        {
            continue;
        }
        let meta = entry.metadata().ok()?;
        if files::plain(&meta) {
            result.push((path, meta.modified().ok()?));
        }
    }
    Some(result)
}

/// 提取精确匹配的主摘要或恢复摘要。
fn archive_digest(path: &Path) -> Option<&str> {
    let stem = path
        .file_name()?
        .to_str()?
        .strip_prefix("library-")?
        .strip_suffix(".json")?;
    let (digest, size) = stem
        .strip_prefix("recovery-")
        .map_or((stem, 16), |name| (name, 64));
    (digest.len() == size
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(digest)
}

/// 核验实际摘要和应用生成的信封。
fn verify(mut file: File, stamp: FileStamp, path: &Path) -> bool {
    let Some(expected) = archive_digest(path) else {
        return false;
    };
    if stamp.len() > MAX_ROTATION_BYTES {
        return false;
    }
    let mut bytes = Vec::new();
    if (&mut file)
        .take(stamp.len() + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 != stamp.len()
        || FileStamp::read(&file).ok() != Some(stamp)
    {
        return false;
    }
    let matches = if expected.len() == 16 {
        expected == &fnv1a_128_hex(&bytes)[..16]
    } else {
        expected == sha256_hex(&bytes)
    };
    matches
        && serde_json::from_slice::<SyncEnvelope>(&bytes).is_ok_and(|envelope| {
            is_supported_sync_version(envelope.sync_version)
                && serde_json::to_vec_pretty(&envelope).is_ok_and(|encoded| encoded == bytes)
        })
}
