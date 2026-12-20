//! 对象先行净化：剥离本机路径与未经云端核实的附件登记，防止假元数据自证已上传。

use crate::envelope::{reproject_primary_pdf, strip_local_note_fields, strip_local_paper_fields};
use litboard_protocol::{NoteSnapshot, PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeSet;

/// 对象先行净化结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SanitizeResult {
    /// 净化后的工作区快照。
    pub workspace: WorkspaceSnapshot,
    /// 被剥离的未核实云端登记数量。
    pub stripped: usize,
}

/// 消毒并验证云端相对对象名，拒绝越界路径、绝对路径与控制字符。
pub fn safe_cloud_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains('\0') {
        return None;
    }
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.chars().any(char::is_control) {
            return None;
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// 判断给定云端名是否已在核实集合或远端清单中确认存在。
fn is_cloud_name_confirmed(
    name: &str,
    verified: &BTreeSet<String>,
    known_remote: &BTreeSet<String>,
) -> bool {
    verified.contains(name) || known_remote.contains(name)
}

/// 剥离单篇文献中未核实的云端登记并重新投影主 PDF 字段。
fn sanitize_paper_cloud_refs(
    paper: &mut PaperSnapshot,
    verified: &BTreeSet<String>,
    known_remote: &BTreeSet<String>,
) -> usize {
    let mut stripped = 0;
    for att in &mut paper.attachments {
        if let Some(name) = safe_cloud_name(&att.cloud_name) {
            if !is_cloud_name_confirmed(&name, verified, known_remote) {
                att.cloud_name.clear();
                att.cloud_hash = None;
                att.cloud_size = None;
                stripped += 1;
            }
        } else if !att.cloud_name.is_empty() {
            att.cloud_name.clear();
            att.cloud_hash = None;
            att.cloud_size = None;
            stripped += 1;
        }
    }
    stripped += sanitize_snapshot_annotations(paper, verified, known_remote);
    reproject_primary_pdf(paper);
    stripped
}

/// 剥离截图批注中未核实的云端登记。
fn sanitize_snapshot_annotations(
    paper: &mut PaperSnapshot,
    verified: &BTreeSet<String>,
    known_remote: &BTreeSet<String>,
) -> usize {
    let mut stripped = 0;
    for ann in &mut paper.pdf_annotations {
        if ann.kind != "snapshot" {
            continue;
        }
        let Some(raw_name) = ann.cloud_name.as_deref() else {
            continue;
        };
        if raw_name.is_empty() {
            continue;
        }
        let confirmed = safe_cloud_name(raw_name)
            .is_some_and(|n| is_cloud_name_confirmed(&n, verified, known_remote));
        if !confirmed {
            ann.cloud_name = None;
            ann.cloud_hash = None;
            ann.cloud_size = None;
            stripped += 1;
        }
    }
    stripped
}

/// 剥离笔记资产中未核实的云端登记。
fn sanitize_note_cloud_refs(
    note: &mut NoteSnapshot,
    verified: &BTreeSet<String>,
    known_remote: &BTreeSet<String>,
) -> usize {
    let mut stripped = 0;
    if let Some(assets) = &mut note.assets {
        for asset in assets {
            if asset.cloud_name.is_empty() {
                continue;
            }
            let confirmed = safe_cloud_name(&asset.cloud_name)
                .is_some_and(|n| is_cloud_name_confirmed(&n, verified, known_remote));
            if !confirmed {
                asset.cloud_name.clear();
                asset.cloud_hash.clear();
                asset.cloud_size = None;
                stripped += 1;
            }
        }
    }
    stripped
}

/// 对象先行净化：恒剥离本机路径；当提供远端清单时同步剥离未核实云端登记。
pub fn sanitize_cloud_assets(
    workspace: &WorkspaceSnapshot,
    verified: &BTreeSet<String>,
    known_remote: Option<&BTreeSet<String>>,
    scope: Option<&BTreeSet<String>>,
) -> SanitizeResult {
    let mut out = workspace.clone();
    let mut stripped = 0;
    for paper in &mut out.papers {
        *paper = strip_local_paper_fields(paper);
        let key = format!("papers:{}", paper.id.as_str());
        if let Some(remote_set) = known_remote
            && scope.is_none_or(|s| s.contains(&key))
        {
            stripped += sanitize_paper_cloud_refs(paper, verified, remote_set);
        }
    }
    for note in &mut out.notes {
        *note = strip_local_note_fields(note);
        let key = format!("notes:{}", note.id);
        if let Some(remote_set) = known_remote
            && scope.is_none_or(|s| s.contains(&key))
        {
            stripped += sanitize_note_cloud_refs(note, verified, remote_set);
        }
    }
    SanitizeResult { workspace: out, stripped }
}

/// 提取工作区中所有有效实体登记的云端对象名集合。
pub fn collect_registered_cloud_names(workspace: &WorkspaceSnapshot) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for paper in workspace.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for att in &paper.attachments {
            if let Some(name) = safe_cloud_name(&att.cloud_name) {
                names.insert(name);
            }
        }
        for ann in &paper.pdf_annotations {
            if ann.kind == "snapshot"
                && let Some(raw) = ann.cloud_name.as_deref()
                && let Some(name) = safe_cloud_name(raw)
            {
                names.insert(name);
            }
        }
    }
    collect_note_cloud_names(workspace, &mut names);
    names
}

/// 收集未删除独立笔记中登记的云端资产对象名。
fn collect_note_cloud_names(workspace: &WorkspaceSnapshot, names: &mut BTreeSet<String>) {
    for note in workspace.notes.iter().filter(|n| n.deleted_at.is_none()) {
        for asset in note.assets.as_deref().unwrap_or(&[]) {
            if let Some(name) = safe_cloud_name(&asset.cloud_name) {
                names.insert(name);
            }
        }
    }
}
