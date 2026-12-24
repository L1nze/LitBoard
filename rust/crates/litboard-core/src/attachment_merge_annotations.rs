//! 合并时保留来源附件和批注的映射。

use crate::signature::entity_sha1_hash;
use litboard_model::AnnotationSnapshot;
use std::collections::{HashMap, HashSet};

type Aliases = HashMap<String, String>;

/// 单个来源条目到合并结果的定位映射。
#[derive(Default)]
pub struct SourceAliases {
    attachments: Aliases,
    primary: String,
    annotations: HashMap<(String, String), String>,
    by_annotation: HashMap<String, (String, String)>,
}

impl SourceAliases {
    /// 保存来源附件别名及其主件。
    pub(super) fn new(attachments: Aliases, primary: &str) -> Self {
        let primary = attachments.get(primary).cloned().unwrap_or_default();
        Self { attachments, primary, ..Self::default() }
    }

    /// 按来源附件找到实际保留的附件。
    fn attachment(&self, attachment: &str) -> String {
        if attachment.is_empty() {
            self.primary.clone()
        } else {
            self.attachments.get(attachment).map_or_else(|| attachment.to_owned(), Clone::clone)
        }
    }

    /// 解析来源附件与批注标识的新定位。
    pub fn resolve(&self, attachment: &str, annotation: &str) -> (String, String) {
        if attachment.is_empty() && let Some(target) = self.by_annotation.get(annotation) {
            return target.clone();
        }
        let attachment = self.attachment(attachment);
        let annotation = self.annotations.get(&(attachment.clone(), annotation.to_owned()))
            .cloned().unwrap_or_else(|| annotation.to_owned());
        (attachment, annotation)
    }

    /// 记录同源批注的实际保留位置。
    fn register(&mut self, original: String, ann: &AnnotationSnapshot) {
        self.annotations.entry((ann.attachment_id.clone(), original.clone())).or_insert_with(|| ann.id.clone());
        self.by_annotation.entry(original).or_insert_with(|| (ann.attachment_id.clone(), ann.id.clone()));
    }
}

/// 合并前两方各自的定位映射。
pub struct PaperMergeAliases {
    /// 主条目原有定位。
    pub base: SourceAliases,
    /// 被并入条目原有定位。
    pub incoming: SourceAliases,
}

/// 批注按标识及实际附件去重，保留更新版本。
pub(super) struct AnnotationMerge {
    pub(super) annotations: Vec<AnnotationSnapshot>,
    used: HashMap<String, usize>,
    reserved: HashSet<String>,
}

impl AnnotationMerge {
    /// 预留两方原始标识，避免覆盖其他批注。
    pub(super) fn new(base: &[AnnotationSnapshot], incoming: &[AnnotationSnapshot]) -> Self {
        Self {
            annotations: Vec::with_capacity(base.len() + incoming.len()),
            used: HashMap::new(),
            reserved: base.iter().chain(incoming).map(|ann| ann.id.clone()).collect(),
        }
    }

    /// 合并全部来源批注并登记重编号别名。
    pub(super) fn append_all(&mut self, incoming: &[AnnotationSnapshot], aliases: &mut SourceAliases, primary: &str) {
        for mut ann in incoming.iter().cloned() {
            let original = ann.id.clone();
            ann.attachment_id = aliases.attachment(&ann.attachment_id);
            if ann.attachment_id.is_empty() { ann.attachment_id = primary.to_owned(); }
            let pos = self.append(ann);
            aliases.register(original, &self.annotations[pos]);
        }
    }

    /// 按保留标识合并批注并采用较新版本。
    fn append(&mut self, mut ann: AnnotationSnapshot) -> usize {
        ann.id = self.target_id(&ann);
        if let Some(&pos) = self.used.get(&ann.id) {
            if ann.updated_at > self.annotations[pos].updated_at {
                self.annotations[pos] = ann;
            }
            return pos;
        }
        let pos = self.annotations.len();
        self.used.insert(ann.id.clone(), pos);
        self.annotations.push(ann);
        pos
    }

    /// 冲突批注使用来源标识和实际附件派生标识。
    fn target_id(&self, ann: &AnnotationSnapshot) -> String {
        if self.used.get(&ann.id).is_none_or(|&pos| self.annotations[pos].attachment_id == ann.attachment_id) {
            return ann.id.clone();
        }
        let hash = entity_sha1_hash(&(&ann.id, &ann.attachment_id));
        let stem = format!("ann_merge_{hash}");
        let mut id = stem.clone();
        let mut seq = 2;
        loop {
            if let Some(&pos) = self.used.get(&id) {
                if self.annotations[pos].attachment_id == ann.attachment_id { return id; }
            } else if !self.reserved.contains(&id) {
                return id;
            }
            id = format!("{stem}_{seq}");
            seq += 1;
        }
    }
}
