//! 普通同步只规划有效登记与有本地源件的目标目录。

use crate::assets_sync::sanitize_seg;
use crate::sanitize::safe_cloud_name;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

/// 收集实际待补源件的直接目标父目录。
pub(super) fn pending_parents(ws: &WorkspaceSnapshot) -> BTreeMap<String, usize> {
    let mut parents = BTreeMap::new();
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        count_pending_paper(paper, &mut parents);
    }
    for note in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
        for asset in note.assets.iter().flatten() {
            let target = format!("notes/{}/pending", sanitize_seg(&note.id));
            if Path::new(&asset.path).is_file() {
                count_pending(&mut parents, &asset.cloud_name, &target);
            }
        }
    }
    parents
}

/// 统计文献附件及截图的默认父目录。
fn count_pending_paper(paper: &PaperSnapshot, parents: &mut BTreeMap<String, usize>) {
    let pid = paper.id.as_str();
    let primary = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| &a.id);
    for asset in &paper.attachments {
        let path = Path::new(&asset.path);
        let target = if asset.kind == "snapshot" && path.is_dir() {
            format!("{pid}/{}.zip", asset.id.as_str())
        } else if asset.kind != "snapshot" && path.is_file() {
            if primary == Some(&asset.id) { format!("{pid}.pdf") }
            else { format!("{pid}/{}.pdf", asset.id.as_str()) }
        } else { continue; };
        count_pending(parents, &asset.cloud_name, &target);
    }
    for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        if ann.image_path.as_deref().is_some_and(|p| Path::new(p).is_file()) {
            count_pending(parents, ann.cloud_name.as_deref().unwrap_or_default(), &format!("snapshots/{pid}/{}.png", ann.id));
        }
    }
}

/// 只统计没有有效登记的合法默认目标。
fn count_pending(parents: &mut BTreeMap<String, usize>, registered: &str, target: &str) {
    if safe_cloud_name(registered).is_none() && let Some(name) = safe_cloud_name(target) {
        let parent = name.rsplit_once('/').map_or("", |(p, _)| p);
        *parents.entry(parent.to_owned()).or_default() += 1;
    }
}

/// 为附件净化限定有效实体范围。
pub(super) fn active_scope(ws: &WorkspaceSnapshot) -> BTreeSet<String> {
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| format!("papers:{}", p.id.as_str()))
        .chain(ws.notes.iter().filter(|n| n.deleted_at.is_none()).map(|n| format!("notes:{}", n.id))).collect()
}
