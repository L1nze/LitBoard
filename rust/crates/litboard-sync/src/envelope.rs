//! 同步信封构建、版本兼容校验、本机路径剥离/恢复与内容哈希计算。

use crate::SyncError;
use litboard_protocol::{NoteSnapshot, PaperSnapshot, WorkspaceSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// 当前最高同步协议版本（对齐 `js/sync.js` `SYNC_VERSION = 6`）。
pub const SYNC_VERSION: u16 = 6;
/// 兼容读取的最早同步协议版本（v3）。
pub const LEGACY_SYNC_VERSION: u16 = 3;

/// 云端 `litboard-library.json` 同步信封。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEnvelope {
    /// 同步协议版本（旧 v3 文件可能省略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_version: Option<u16>,
    /// 文献列表（含墓碑，已剥离本机路径）。
    #[serde(default)]
    pub papers: Vec<PaperSnapshot>,
    /// 独立笔记列表（含墓碑，已剥离资产本机路径）。
    #[serde(default)]
    pub notes: Vec<NoteSnapshot>,
    /// 文件夹列表（含墓碑）。
    #[serde(default)]
    pub folders: Vec<litboard_protocol::FolderSnapshot>,
    /// 智能检索列表（含墓碑）。
    #[serde(default)]
    pub saved_searches: Vec<litboard_protocol::SavedSearchSnapshot>,
    /// 有效标签颜色映射。
    #[serde(default)]
    pub tag_colors: BTreeMap<String, String>,
    /// 标签颜色完整记录（含墓碑）。
    #[serde(default)]
    pub tag_color_records: Vec<litboard_protocol::TagColorRecordSnapshot>,
}

/// 校验同步版本号是否在允许区间 `[3, 6]`（缺失按 v3 兼容）。
pub fn is_supported_sync_version(version: Option<u16>) -> bool {
    match version {
        None => true,
        Some(v) => (LEGACY_SYNC_VERSION..=SYNC_VERSION).contains(&v),
    }
}

/// 剥离单篇文献的本机路径与同步签名，返回可上云形态。
pub fn strip_local_paper_fields(paper: &PaperSnapshot) -> PaperSnapshot {
    let mut out = paper.clone();
    out.pdf_path.clear();
    out.pdf_sync_signature.clear();
    for att in &mut out.attachments {
        att.path.clear();
        att.sync_signature.clear();
    }
    for ann in &mut out.pdf_annotations {
        if ann.kind == "snapshot" {
            ann.image_path = None;
        }
    }
    out
}

/// 剥离单条笔记资产的本机路径，返回可上云形态。
pub fn strip_local_note_fields(note: &NoteSnapshot) -> NoteSnapshot {
    let mut out = note.clone();
    if let Some(assets) = &mut out.assets {
        for asset in assets {
            asset.path.clear();
        }
    }
    out
}

/// 按附件 ID 与截图批注 ID 回填远端文献中的本机路径和同步签名。
pub fn restore_local_paper_fields(remote: &PaperSnapshot, local: &PaperSnapshot) -> PaperSnapshot {
    let mut out = strip_local_paper_fields(remote);
    let local_atts: HashMap<&str, (&str, &str)> = local
        .attachments
        .iter()
        .map(|a| (a.id.as_str(), (a.path.as_str(), a.sync_signature.as_str())))
        .collect();
    for att in &mut out.attachments {
        if let Some((path, sig)) = local_atts.get(att.id.as_str()) {
            att.path = (*path).to_owned();
            att.sync_signature = (*sig).to_owned();
        }
    }
    restore_snapshot_paths(&mut out, local);
    reproject_primary_pdf(&mut out);
    out
}

/// 回填截图批注的本机图片路径。
fn restore_snapshot_paths(target: &mut PaperSnapshot, local: &PaperSnapshot) {
    let local_snaps: HashMap<&str, &str> = local
        .pdf_annotations
        .iter()
        .filter(|a| a.kind == "snapshot")
        .filter_map(|a| a.image_path.as_deref().map(|p| (a.id.as_str(), p)))
        .collect();
    for ann in &mut target.pdf_annotations {
        if ann.kind == "snapshot" {
            ann.image_path = local_snaps.get(ann.id.as_str()).map(|p| (*p).to_owned());
        }
    }
}

/// 按首条 PDF 附件重新投影文献兼容字段。
pub fn reproject_primary_pdf(paper: &mut PaperSnapshot) {
    if let Some(pdf) = paper.attachments.iter().find(|a| a.kind == "pdf") {
        paper.pdf_file_name = pdf.file_name.clone();
        paper.pdf_path = pdf.path.clone();
        paper.pdf_fingerprint = pdf.fingerprint.clone();
        paper.pdf_cloud_name = pdf.cloud_name.clone();
        paper.pdf_sync_signature = pdf.sync_signature.clone();
    } else {
        paper.pdf_file_name.clear();
        paper.pdf_path.clear();
        paper.pdf_fingerprint.clear();
        paper.pdf_cloud_name.clear();
        paper.pdf_sync_signature.clear();
    }
}

/// 按文件名与云端名回填远端笔记资产的本机路径。
pub fn restore_local_note_fields(remote: &NoteSnapshot, local: &NoteSnapshot) -> NoteSnapshot {
    let mut out = strip_local_note_fields(remote);
    let local_assets = local.assets.as_deref().unwrap_or(&[]);
    if let Some(assets) = &mut out.assets {
        for asset in assets {
            if let Some(found) = local_assets
                .iter()
                .find(|c| c.file_name == asset.file_name && c.cloud_name == asset.cloud_name)
            {
                asset.path = found.path.clone();
            }
        }
    }
    out
}

/// 将工作区快照转换为 `SYNC_VERSION = 6` 同步信封。
pub fn create_sync_envelope(workspace: &WorkspaceSnapshot) -> SyncEnvelope {
    let papers = workspace.papers.iter().map(strip_local_paper_fields).collect();
    let notes = workspace.notes.iter().map(strip_local_note_fields).collect();
    let tag_colors = rebuild_tag_colors(&workspace.tag_color_records, &workspace.tag_colors);
    SyncEnvelope {
        sync_version: Some(SYNC_VERSION),
        papers,
        notes,
        folders: workspace.folders.clone(),
        saved_searches: workspace.saved_searches.clone(),
        tag_colors,
        tag_color_records: workspace.tag_color_records.clone(),
    }
}

/// 从标签记录表重建有效标签颜色映射。
pub(crate) fn rebuild_tag_colors(
    records: &[litboard_protocol::TagColorRecordSnapshot],
    fallback: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    if records.is_empty() {
        return fallback.clone();
    }
    let mut out = BTreeMap::new();
    for rec in records {
        if rec.deleted_at.is_none() && !rec.color.is_empty() {
            out.insert(rec.tag.clone(), rec.color.clone());
        }
    }
    out
}

/// 解析并校验 JSON 文本为同步信封，拒绝大于 v6 或小于 v3 的版本。
pub fn parse_sync_envelope(raw: &str) -> Result<SyncEnvelope, SyncError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !value.is_object() {
        return Err(SyncError::InvalidPayload("同步文件根节点须为 JSON 对象".into()));
    }
    let envelope: SyncEnvelope =
        serde_json::from_value(value).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !is_supported_sync_version(envelope.sync_version) {
        return Err(SyncError::UnsupportedVersion(envelope.sync_version.unwrap_or(0)));
    }
    Ok(envelope)
}

impl SyncEnvelope {
    /// 将信封还原为 `WorkspaceSnapshot`。
    pub fn to_workspace(&self) -> WorkspaceSnapshot {
        let tag_colors = rebuild_tag_colors(&self.tag_color_records, &self.tag_colors);
        WorkspaceSnapshot {
            papers: self.papers.clone(),
            notes: self.notes.clone(),
            folders: self.folders.clone(),
            saved_searches: self.saved_searches.clone(),
            tag_colors,
            tag_color_records: self.tag_color_records.clone(),
        }
    }
}

/// 计算工作区稳定内容哈希（忽略本机路径与 `lastReadAt`）。
pub fn workspace_content_hash(workspace: &WorkspaceSnapshot) -> String {
    let mut normalized = create_sync_envelope(workspace);
    normalized.papers.sort_by(|a, b| a.id.cmp(&b.id));
    for paper in &mut normalized.papers {
        paper.last_read_at = None;
    }
    normalized.notes.sort_by(|a, b| a.id.cmp(&b.id));
    normalized.folders.sort_by(|a, b| a.id.cmp(&b.id));
    normalized.saved_searches.sort_by(|a, b| a.id.cmp(&b.id));
    normalized.tag_color_records.sort_by(|a, b| a.tag.cmp(&b.tag));
    let bytes = serde_json::to_vec(&normalized).unwrap_or_default();
    fnv1a_128_hex(&bytes)
}

/// 计算字节切片的 128 位 FNV-1a 十六进制摘要（稳定、纯 Rust 零依赖）。
pub(crate) fn fnv1a_128_hex(bytes: &[u8]) -> String {
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for &byte in bytes {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    format!("{hash:032x}")
}
