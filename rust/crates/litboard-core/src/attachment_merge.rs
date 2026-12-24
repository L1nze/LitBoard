//! 多附件合并、旧主 PDF 投影及批注归属重映射。

use litboard_model::{AttachmentSnapshot, PaperSnapshot, normalize_hex64, valid_id};
#[path = "attachment_merge_annotations.rs"]
mod annotations;
use annotations::AnnotationMerge;
pub use annotations::{PaperMergeAliases, SourceAliases};
use litboard_types::AttachmentId;
use std::collections::{HashMap, HashSet};

/// 附件按指纹、路径、ID 依次匹配，保留第一份及其全部别名键。
struct AttachmentMerge {
    attachments: Vec<AttachmentSnapshot>,
    by_fingerprint: HashMap<String, usize>,
    by_path: HashMap<String, usize>,
    by_id: HashMap<String, usize>,
    used_ids: HashSet<String>,
    reserved_ids: HashSet<String>,
}

type Aliases = HashMap<String, String>;

impl AttachmentMerge {
    /// 初始化附件合并索引并预留两方已有标识。
    fn new(existing: &[AttachmentSnapshot], incoming: &[AttachmentSnapshot]) -> Self {
        Self {
            attachments: Vec::with_capacity(existing.len() + incoming.len()),
            by_fingerprint: HashMap::new(),
            by_path: HashMap::new(),
            by_id: HashMap::new(),
            used_ids: HashSet::new(),
            reserved_ids: existing
                .iter()
                .chain(incoming)
                .map(|a| a.id.as_str().to_owned())
                .collect(),
        }
    }

    /// 合并重复附件的空字段或新增附件，登记别名。
    fn append(&mut self, att: &AttachmentSnapshot) -> String {
        let fingerprint = att.fingerprint.to_ascii_lowercase();
        let path = att.path.to_lowercase();
        let id = att.id.as_str();
        let pos = if let Some(pos) = self.find(att, &fingerprint, &path) {
            let kept = &mut self.attachments[pos];
            fill(&mut kept.path, &att.path);
            fill(&mut kept.file_name, &att.file_name);
            fill(&mut kept.fingerprint, &att.fingerprint);
            fill(&mut kept.cloud_name, &att.cloud_name);
            fill(&mut kept.sync_signature, &att.sync_signature);
            pos
        } else {
            self.append_unique(att)
        };
        self.register(fingerprint, path, id, pos)
    }

    /// 依指纹、路径和兼容标识查找已有附件。
    fn find(&self, att: &AttachmentSnapshot, fingerprint: &str, path: &str) -> Option<usize> {
        self.by_fingerprint
            .get(fingerprint)
            .copied()
            .or_else(|| {
                self.by_path
                    .get(path)
                    .copied()
                    .filter(|&i| !fingerprints_conflict(&self.attachments[i], att))
            })
            .or_else(|| {
                self.by_id
                    .get(att.id.as_str())
                    .copied()
                    .filter(|&i| compatible_id(&self.attachments[i], att))
            })
    }

    /// 添加独立附件并为冲突或非法标识重新编号。
    fn append_unique(&mut self, att: &AttachmentSnapshot) -> usize {
        let id = att.id.as_str();
        let mut kept = att.clone();
        if !valid_id(id) || self.used_ids.contains(id) || self.by_id.contains_key(id) {
            let mut seq = self.attachments.len() + 1;
            let new_id = loop {
                let candidate = format!("att_import_{seq}");
                if !self.used_ids.contains(&candidate) && !self.reserved_ids.contains(&candidate) {
                    break candidate;
                }
                seq += 1;
            };
            kept.id = AttachmentId::new(new_id).expect("attachment id");
        }
        self.used_ids.insert(kept.id.as_str().to_owned());
        let pos = self.attachments.len();
        self.attachments.push(kept);
        pos
    }

    /// 登记被去重副本的别名键，供同批后续附件匹配。
    fn register(&mut self, fingerprint: String, path: String, id: &str, pos: usize) -> String {
        if !fingerprint.is_empty() {
            self.by_fingerprint.entry(fingerprint).or_insert(pos);
        }
        if !path.is_empty() {
            self.by_path.entry(path).or_insert(pos);
        }
        if valid_id(id) {
            self.by_id.entry(id.to_owned()).or_insert(pos);
        }
        let kept_id = self.attachments[pos].id.as_str().to_owned();
        self.by_id.entry(kept_id.clone()).or_insert(pos);
        kept_id
    }

    /// 批量合并附件并记录同源标识的首个对应关系。
    fn append_all(&mut self, attachments: &[AttachmentSnapshot]) -> Aliases {
        let mut aliases = Aliases::new();
        for att in attachments {
            let kept = self.append(att);
            // 同一来源重复使用 ID 时，已有批注只能确定地归到第一份附件。
            aliases.entry(att.id.as_str().to_owned()).or_insert(kept);
        }
        aliases
    }
}

/// 判断两个非空附件指纹是否冲突。
fn fingerprints_conflict(a: &AttachmentSnapshot, b: &AttachmentSnapshot) -> bool {
    !a.fingerprint.is_empty()
        && !b.fingerprint.is_empty()
        && !a.fingerprint.eq_ignore_ascii_case(&b.fingerprint)
}

/// 检查同标识附件的类型、指纹和路径是否兼容。
fn compatible_id(a: &AttachmentSnapshot, b: &AttachmentSnapshot) -> bool {
    if a.kind != b.kind || fingerprints_conflict(a, b) {
        return false;
    }
    // 两份仅含不同本地路径的附件也可能复用了导入生成的 ID，不能丢掉其中一份。
    !(a.fingerprint.is_empty()
        && b.fingerprint.is_empty()
        && !a.path.is_empty()
        && !b.path.is_empty()
        && a.path.to_lowercase() != b.path.to_lowercase())
}

/// 仅在原附件字段为空时填入候选值。
fn fill(target: &mut String, incoming: &str) {
    if target.is_empty() {
        *target = incoming.to_owned();
    }
}

/// 收敛附件、批注并返回两方原始定位映射。
pub(crate) fn merge_attachments(base: &mut PaperSnapshot, incoming: Option<&PaperSnapshot>) -> PaperMergeAliases {
    let original = attachments_with_legacy(base);
    let additions = incoming.map(attachments_with_legacy).unwrap_or_default();
    let mut merge = AttachmentMerge::new(&original, &additions);
    let mut aliases = SourceAliases::new(merge.append_all(&original), primary_id(&original));
    let existing_len = merge.attachments.len();
    let mut added = SourceAliases::new(merge.append_all(&additions), primary_id(&additions));
    if !original.iter().any(|a| a.kind == "pdf") {
        promote_incoming(&mut merge.attachments, existing_len);
    }
    base.attachments = merge.attachments;
    let primary = primary_id(&base.attachments);
    let incoming_annotations = incoming.map_or(&[][..], |p| p.pdf_annotations.as_slice());
    let mut annotations = AnnotationMerge::new(&base.pdf_annotations, incoming_annotations);
    annotations.append_all(&base.pdf_annotations, &mut aliases, primary);
    annotations.append_all(incoming_annotations, &mut added, primary);
    base.pdf_annotations = annotations.annotations;
    project_primary(base);
    PaperMergeAliases { base: aliases, incoming: added }
}

/// 获取来源的首个PDF附件标识。
fn primary_id(attachments: &[AttachmentSnapshot]) -> &str {
    attachments.iter().find(|a| a.kind == "pdf").map_or("", |a| a.id.as_str())
}

/// 无原主 PDF 时，将首个新 PDF 置首。
fn promote_incoming(attachments: &mut Vec<AttachmentSnapshot>, existing_len: usize) {
    if let Some(offset) = attachments[existing_len..]
        .iter()
        .position(|a| a.kind == "pdf")
    {
        let primary = attachments.remove(existing_len + offset);
        attachments.insert(existing_len, primary);
    }
    attachments.rotate_left(existing_len);
}

/// 以首个PDF更新旧主附件字段及无归属批注。
fn project_primary(base: &mut PaperSnapshot) {
    if let Some(primary) = base.attachments.iter().find(|a| a.kind == "pdf") {
        base.pdf_path = primary.path.clone();
        base.pdf_file_name = primary.file_name.clone();
        base.pdf_fingerprint = primary.fingerprint.clone();
        base.pdf_cloud_name = primary.cloud_name.clone();
        base.pdf_sync_signature = primary.sync_signature.clone();
        for ann in base
            .pdf_annotations
            .iter_mut()
            .filter(|a| a.attachment_id.is_empty())
        {
            ann.attachment_id = primary.id.as_str().to_owned();
        }
    }
}

/// 在缺少PDF附件时将旧主附件元数据转为附件。
fn attachments_with_legacy(paper: &PaperSnapshot) -> Vec<AttachmentSnapshot> {
    let mut attachments = paper.attachments.clone();
    let has_legacy = !paper.pdf_path.is_empty()
        || !paper.pdf_file_name.is_empty()
        || !paper.pdf_fingerprint.is_empty()
        || !paper.pdf_cloud_name.is_empty();
    if has_legacy && !attachments.iter().any(|a| a.kind == "pdf") {
        attachments.insert(
            0,
            AttachmentSnapshot {
                id: AttachmentId::new(format!("att_legacy_{}", paper.id.as_str()))
                    .expect("legacy attachment id"),
                kind: "pdf".into(),
                file_name: paper.pdf_file_name.clone(),
                path: paper.pdf_path.clone(),
                fingerprint: normalize_hex64(&paper.pdf_fingerprint),
                cloud_name: paper.pdf_cloud_name.clone(),
                sync_signature: paper.pdf_sync_signature.clone(),
                source_library_id: paper.source_library_id.clone(),
                zotero_key: None,
                cloud_hash: None,
                cloud_size: None,
                added_at: paper.added_at,
            },
        );
    }
    attachments
}
