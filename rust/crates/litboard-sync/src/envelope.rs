//! 同步信封构建、版本兼容校验、本机路径剥离/恢复与内容哈希计算。

use crate::SyncError;
use litboard_protocol::{NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, WorkspaceSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

/// 按附件身份回填本机路径和同步签名。
pub fn restore_local_paper_fields(remote: &PaperSnapshot, local: &PaperSnapshot) -> PaperSnapshot {
    let mut out = strip_local_paper_fields(remote);
    let mut local_atts: HashMap<&str, &litboard_protocol::AttachmentSnapshot> = HashMap::new();
    for att in &local.attachments {
        local_atts.entry(att.id.as_str()).or_insert(att);
    }
    for att in &mut out.attachments {
        if let Some(old) = local_atts.get(att.id.as_str())
            && same_asset_content(att.cloud_hash.as_deref(), old.cloud_hash.as_deref(), &att.fingerprint, &old.fingerprint,
                &att.cloud_name, &old.cloud_name)
        {
            att.path.clone_from(&old.path);
            att.sync_signature.clone_from(&old.sync_signature);
        }
    }
    restore_snapshot_paths(&mut out, local);
    reproject_primary_pdf(&mut out);
    out
}

/// 云端内容变更时不能把旧本机文件绑定到新附件，避免反向覆盖。
fn same_asset_content(next_hash: Option<&str>, old_hash: Option<&str>, next_fp: &str, old_fp: &str,
    next_name: &str, old_name: &str) -> bool {
    let next_hash = next_hash.unwrap_or_default();
    let old_hash = old_hash.unwrap_or_default();
    if !next_fp.is_empty() && !old_fp.is_empty() && !next_fp.eq_ignore_ascii_case(old_fp) {
        return false;
    }
    if !next_hash.is_empty() && !old_hash.is_empty() {
        return next_hash.eq_ignore_ascii_case(old_hash);
    }
    if !next_fp.is_empty() && !old_fp.is_empty() { return true; }
    next_hash.is_empty() && old_hash.is_empty() && next_name == old_name
}

/// 回填截图批注的本机图片路径。
fn restore_snapshot_paths(target: &mut PaperSnapshot, local: &PaperSnapshot) {
    let mut local_snaps = HashMap::new();
    for ann in local.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        local_snaps.entry((ann.id.as_str(), ann.attachment_id.as_str())).or_insert(ann);
    }
    for ann in &mut target.pdf_annotations {
        if ann.kind == "snapshot" && let Some(old) = local_snaps.get(&(ann.id.as_str(), ann.attachment_id.as_str()))
            && same_asset_content(ann.cloud_hash.as_deref(), old.cloud_hash.as_deref(), "", "",
                ann.cloud_name.as_deref().unwrap_or(""), old.cloud_name.as_deref().unwrap_or("")) {
            ann.image_path.clone_from(&old.image_path);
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
        let mut used = BTreeSet::new();
        for asset in assets {
            if let Some((index, found)) = local_assets.iter().enumerate().find(|(index, c)| {
                !used.contains(index) && c.file_name == asset.file_name && c.cloud_name == asset.cloud_name
                    && same_asset_content(Some(&asset.cloud_hash), Some(&c.cloud_hash), "", "", &asset.cloud_name, &c.cloud_name)
            }) {
                used.insert(index);
                asset.path = found.path.clone();
            }
        }
    }
    out
}

/// 构建云端信封并归一标签颜色。
pub fn create_sync_envelope(workspace: &WorkspaceSnapshot) -> SyncEnvelope {
    let papers = workspace.papers.iter().map(strip_local_paper_fields).collect();
    let notes = workspace.notes.iter().map(strip_local_note_fields).collect();
    let tag_color_records = if workspace.tag_color_records.is_empty() {
        legacy_tag_color_records(&workspace.tag_colors)
    } else {
        workspace.tag_color_records.clone()
    };
    let tag_colors = rebuild_tag_colors(&tag_color_records, &BTreeMap::new());
    SyncEnvelope {
        sync_version: Some(SYNC_VERSION),
        papers,
        notes,
        folders: workspace.folders.clone(),
        saved_searches: workspace.saved_searches.clone(),
        tag_colors,
        tag_color_records,
    }
}

/// 用旧版固定时间补建合法标签颜色记录。
fn legacy_tag_color_records(colors: &BTreeMap<String, String>) -> Vec<TagColorRecordSnapshot> {
    let mut records = BTreeMap::new();
    for (tag, color) in colors {
        let tag = tag.trim();
        if !tag.is_empty() && let Some(hex) = color.strip_prefix('#')
            && hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            records.insert(tag.to_owned(), TagColorRecordSnapshot {
                tag: tag.to_owned(), color: color.to_ascii_lowercase(), updated_at: 1, deleted_at: None,
            });
        }
    }
    records.into_values().collect()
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
    parse_with_presence(raw).map(|(envelope, _)| envelope)
}

/// 记录缺失集合并迁移旧标签颜色。
pub(crate) fn parse_with_presence(raw: &str) -> Result<(SyncEnvelope, Vec<String>), SyncError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !value.is_object() {
        return Err(SyncError::InvalidPayload("同步文件根节点须为 JSON 对象".into()));
    }
    let legacy_colors = value.get("tagColorRecords").is_none();
    let omitted = ["papers", "notes", "folders", "savedSearches", "tagColorRecords"]
        .into_iter().filter(|key| value.get(*key).is_none()).map(str::to_owned).collect();
    let mut envelope: SyncEnvelope =
        serde_json::from_value(value).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !is_supported_sync_version(envelope.sync_version) {
        return Err(SyncError::UnsupportedVersion(envelope.sync_version.unwrap_or(0)));
    }
    if legacy_colors {
        envelope.tag_color_records = legacy_tag_color_records(&envelope.tag_colors);
    }
    envelope.tag_colors = rebuild_tag_colors(&envelope.tag_color_records, &BTreeMap::new());
    Ok((envelope, omitted))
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
