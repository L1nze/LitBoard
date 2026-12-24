//! 只复制可识别的旧库备份，源文件始终保留。

use super::*;

impl Copies {
    /// 独占复制历史备份，保留原件及回滚清单。
    pub(super) fn copy_backups(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        for src in litboard_assets::backup::database_backups(from)? {
            let dst = to.join(src.file_name().ok_or("备份文件名无效")?);
            if !research_file_exists(&src).map_err(error)? { return Err("备份源已变化".into()); }
            let mut input = fs::File::open(&src).map_err(error)?;
            let mut output = fs::File::create_new(&dst).map_err(error)?;
            self.backups.push(dst.clone());
            std::io::copy(&mut input, &mut output).map_err(error)?;
            output.sync_all().map_err(error)?;
            if sha256_file(&src)? != sha256_file(&dst)? { return Err("历史备份校验失败".into()); }
        }
        Ok(())
    }
}
