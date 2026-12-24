//! 根调研库随文献库复制，源库保留，失败仅撤回本次副本。

use super::{Path, PathBuf, error, fs, sha256_file};
use litboard_db::{
    DatabaseCopyGuard, RESEARCH_MIGRATION_RECORD, copy_database_guarded, research_database_exists,
    research_file_exists,
};
use std::io::Write;

#[derive(Default)]
pub(super) struct ResearchCopy {
    installed: Vec<PathBuf>,
    guard: Option<DatabaseCopyGuard>,
    record: Option<(PathBuf, (String, u64))>,
    committed: bool,
}

impl ResearchCopy {
    /// 复制根调研库及迁移记录，保留源库版本核对句柄。
    pub(super) fn copy(from: &Path, to: &Path) -> Result<Self, String> {
        let mut result = Self::default();
        let source = from.join("research.db");
        let destination = to.join("research.db");
        let record = from.join(RESEARCH_MIGRATION_RECORD);
        let has_record = research_file_exists(&record).map_err(error)?;
        if !research_database_exists(&source).map_err(error)? {
            if has_record {
                return Err("根调研库缺失，不能搬移迁移记录".into());
            }
            return Ok(result);
        }
        result.guard = Some(copy_database_guarded(&source, &destination).map_err(error)?);
        result.installed.push(destination);
        if has_record {
            result.copy_record(&record, &to.join(RESEARCH_MIGRATION_RECORD))?;
        }
        result.verify()?;
        Ok(result)
    }

    /// 独占写入迁移记录并校验内容。
    fn copy_record(&mut self, source: &Path, target: &Path) -> Result<(), String> {
        let hash = sha256_file(source)?;
        let bytes = fs::read(source).map_err(error)?;
        let mut file = fs::File::create_new(target).map_err(error)?;
        self.installed.push(target.to_owned());
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(error)?;
        if sha256_file(target)? != hash {
            return Err("调研库迁移记录校验失败".into());
        }
        self.record = Some((source.to_owned(), hash));
        Ok(())
    }

    /// 发布前检查源库版本和迁移记录是否变化。
    pub(super) fn verify(&self) -> Result<(), String> {
        if let Some(guard) = &self.guard {
            guard.verify_unchanged().map_err(error)?;
        }
        if let Some((path, hash)) = &self.record
            && &sha256_file(path)? != hash
        {
            return Err("复制期间调研库迁移记录发生变化".into());
        }
        Ok(())
    }

    /// 确认副本随文献库搬移提交。
    pub(super) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for ResearchCopy {
    /// 搬移失败时回收本次安装的文件。
    fn drop(&mut self) {
        if !self.committed {
            for path in self.installed.iter().rev() {
                let _ = fs::remove_file(path);
            }
        }
    }
}
