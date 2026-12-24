//! 迁移归属记录使用独占文件安装，失败时回收本次新建内容。

use litboard_db::research_file_exists;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp {
    size: u64,
    modified: SystemTime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SourceStamp {
    database: FileStamp,
    wal: Option<FileStamp>,
    journal: Option<FileStamp>,
}

impl SourceStamp {
    /// 读取主库及日志状态，空 WAL 不参与比较。
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        let database = file_stamp(path)?.ok_or("旧调研库已不存在")?;
        let wal =
            file_stamp(&path.with_file_name("research.db-wal"))?.filter(|stamp| stamp.size > 0);
        let journal = file_stamp(&path.with_file_name("research.db-journal"))?;
        Ok(Self {
            database,
            wal,
            journal,
        })
    }
}

/// 读取已确认普通文件的大小和修改时间。
fn file_stamp(path: &Path) -> Result<Option<FileStamp>, String> {
    if !research_file_exists(path).map_err(error)? {
        return Ok(None);
    }
    let meta = fs::metadata(path).map_err(error)?;
    Ok(Some(FileStamp {
        size: meta.len(),
        modified: meta.modified().map_err(error)?,
    }))
}

pub(super) const OWNER_RECORD: &str = "research.db.litboard-owner.json";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Claim {
    pub token: String,
    pub fingerprint: String,
    pub stamp: SourceStamp,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Migration {
    pub token: String,
    pub fingerprints: Vec<String>,
}

/// 将底层错误转为迁移提示。
fn error(e: impl ToString) -> String {
    e.to_string()
}

/// 生成进程内唯一的迁移及临时文件标识。
pub(super) fn unique_token() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{time}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// 读取已有归属记录，缺失返回空值，损坏明确报错。
pub(super) fn read_record<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    if !research_file_exists(path).map_err(error)? {
        return Ok(None);
    }
    serde_json::from_slice(&fs::read(path).map_err(error)?)
        .map(Some)
        .map_err(|err| format!("调研库迁移记录损坏（{}）：{err}", path.display()))
}

/// 归属记录保持不变，对 checkpoint 等逻辑内容相同的文件状态独占登记。
fn state_path(owner: &Path, stamp: &SourceStamp) -> Result<PathBuf, String> {
    let digest = Sha256::digest(serde_json::to_vec(stamp).map_err(error)?);
    Ok(owner.with_file_name(format!(
        "research.db.litboard-state-{}.json",
        hex::encode(digest)
    )))
}

/// 核对当前文件状态是否已由同一归属记录验证。
pub(super) fn known_stamp(
    owner: &Path,
    claim: &Claim,
    stamp: &SourceStamp,
) -> Result<bool, String> {
    if &claim.stamp == stamp {
        return Ok(true);
    }
    let expected = Claim {
        stamp: stamp.clone(),
        ..claim.clone()
    };
    match read_record::<Claim>(&state_path(owner, stamp)?)? {
        None => Ok(false),
        Some(saved) if saved == expected => Ok(true),
        Some(_) => Err("旧调研库文件状态记录归属冲突".into()),
    }
}

/// 同一归属下独占登记新状态，兼容其他进程已完成登记。
pub(super) fn refresh_claim(path: &Path, previous: &Claim, updated: &Claim) -> Result<(), String> {
    if read_record::<Claim>(path)?.as_ref() != Some(previous) {
        return Err("旧调研库归属记录发生变化，请重试".into());
    }
    if known_stamp(path, previous, &updated.stamp)? {
        return Ok(());
    }
    let mut installed = Installed::default();
    let state = state_path(path, &updated.stamp)?;
    if let Err(err) = installed.write_record(&state, updated) {
        if known_stamp(path, previous, &updated.stamp)? {
            return Ok(());
        }
        return Err(err);
    }
    installed.commit();
    Ok(())
}

#[derive(Default)]
pub(super) struct Installed {
    paths: Vec<PathBuf>,
    committed: bool,
}

impl Installed {
    /// 记录本次操作独占创建的文件，供回滚使用。
    pub(super) fn track(&mut self, path: &Path) {
        self.paths.push(path.to_owned());
    }

    /// 先将记录写入临时文件并刷盘，再独占安装。
    pub(super) fn write_record(
        &mut self,
        path: &Path,
        value: &impl Serialize,
    ) -> Result<(), String> {
        let bytes = serde_json::to_vec(value).map_err(error)?;
        let stage = path.with_file_name(format!(".research-record-{}.tmp", unique_token()));
        let mut file = File::create_new(&stage).map_err(error)?;
        self.track(&stage);
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(error)?;
        drop(file);
        fs::hard_link(&stage, path).map_err(error)?;
        self.track(path);
        fs::remove_file(&stage).map_err(error)?;
        Ok(())
    }

    /// 确认本次安装的文件已提交。
    pub(super) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for Installed {
    /// 未提交时逆序回收本次新建文件。
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for path in self.paths.iter().rev() {
            let _ = fs::remove_file(path);
        }
    }
}
