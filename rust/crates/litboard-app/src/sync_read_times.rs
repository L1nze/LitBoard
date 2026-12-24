//! 同步核对时仅排除最近阅读时间，回写本机时按文献保留更新的时间。

use super::{AppState, Digest, Revision, Sha256, WorkspaceSnapshot};
use std::collections::HashMap;

impl AppState {
    /// 同步版本保留数据库版本、条目内容及本机路径。
    pub(super) fn sync_revision(&self) -> Result<Revision, String> {
        let version = self.library.as_ref().map(|svc| svc.data_version()).transpose().map_err(|e| e.to_string())?;
        let hash = content_revision(self.workspace_ref()).map_err(|e| e.to_string())?;
        Ok(Revision(hash, version))
    }
}

/// 逐篇写入摘要，避免复制整个文献库。
fn content_revision(workspace: &WorkspaceSnapshot) -> serde_json::Result<[u8; 32]> {
    let WorkspaceSnapshot { papers, notes, folders, saved_searches, tag_colors, tag_color_records } = workspace;
    let mut output = digest_io::IoWrapper(Sha256::new());
    serde_json::to_writer(&mut output, &(notes, folders, saved_searches, tag_colors, tag_color_records))?;
    for paper in papers {
        if paper.last_read_at.is_none() {
            serde_json::to_writer(&mut output, paper)?;
        } else {
            let mut copy = paper.clone();
            copy.last_read_at = None;
            serde_json::to_writer(&mut output, &copy)?;
        }
    }
    Ok(output.0.finalize().into())
}

/// 保留本机新阅读时间，不改变已核验的云端基线。
pub(super) fn retain_latest(current: &WorkspaceSnapshot, incoming: &mut WorkspaceSnapshot) {
    let times: HashMap<_, _> = current.papers.iter()
        .filter_map(|paper| paper.last_read_at.map(|time| (paper.id.as_str(), time)))
        .collect();
    if times.is_empty() { return; }
    for paper in &mut incoming.papers {
        paper.last_read_at = paper.last_read_at.max(times.get(paper.id.as_str()).copied());
    }
}

/// 核对时间更新不掩盖内容、附件或其他时间变更。
#[test]
fn only_read_timestamps_are_ignored() {
    let ws = crate::build_synthetic_workspace(2);
    let mut revised = ws.clone();
    let original = content_revision(&ws).unwrap();
    revised.papers[0].last_read_at = Some(123);
    revised.papers[1].last_read_at = None;
    assert_eq!(content_revision(&revised).unwrap(), original);
    revised.papers[0].updated_at += 1;
    assert_ne!(content_revision(&revised).unwrap(), original);
    revised.papers[0].updated_at -= 1;
    revised.papers[0].pdf_path.push_str("-changed");
    assert_ne!(content_revision(&revised).unwrap(), original);
    revised.papers[0].pdf_path.clone_from(&ws.papers[0].pdf_path);
    revised.papers[0].title.push_str("-modified");
    assert_ne!(content_revision(&revised).unwrap(), original);
}
