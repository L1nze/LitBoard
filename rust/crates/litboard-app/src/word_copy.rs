//! Word 内存传输桩的独立副本与无覆盖写入。

use super::{MockWordTransport, WordWireResponse, wire_err, wire_ok};
use std::fs::File;
use std::path::Path;

impl MockWordTransport {
    /// 绝对路径复制文件，虚拟文档只复制域。
    pub(super) fn unlink_copy(&mut self, id: &str, output: Option<&Path>) -> WordWireResponse {
        if self.is_read_only(id) { return wire_err("DOC_READONLY".into(), false); }
        if !self.docs.iter().any(|d| d.id == id) { return wire_err("DOC_NOT_FOUND".into(), false); }
        let source = Path::new(id);
        let target = output.map_or_else(|| default_target(id), Path::to_path_buf);
        let target_id = target.to_string_lossy().into_owned();
        if self.fields_by_doc.contains_key(&target_id) || target.symlink_metadata().is_ok() {
            return wire_err("COPY_EXISTS".into(), false);
        }
        if source.is_absolute() && let Err(e) = copy_file(source, &target) {
            return wire_err(format!("复制文档失败：{e}"), false);
        }
        let mut fields = self.fields_by_doc.get(id).cloned().unwrap_or_default();
        fields.retain(|(code, _)| !code.contains("LitBoard."));
        self.fields_by_doc.insert(target_id.clone(), fields);
        self.unlinked_docs.push(target_id.clone());
        wire_ok(target_id, false)
    }
}

/// 兼容旧桥的默认副本命名。
fn default_target(id: &str) -> std::path::PathBuf {
    let source = Path::new(id);
    if source.is_absolute() {
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let ext = source.extension().unwrap_or_default().to_string_lossy();
        source.with_file_name(format!("{stem}_unlinked.{ext}"))
    } else { format!("{id}_unlinked.docx").into() }
}

/// 排他创建模拟副本。
fn copy_file(source: &Path, target: &Path) -> std::io::Result<()> {
    let mut src = File::open(source)?;
    let mut dst = File::create_new(target)?;
    if let Err(e) = std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()) {
        drop(dst);
        let _ = std::fs::remove_file(target);
        return Err(e);
    }
    Ok(())
}
