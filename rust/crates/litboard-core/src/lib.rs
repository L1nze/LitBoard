//! LitBoard 核心领域逻辑：签名、增量冲突裁决、去重合并与撤销栈。

#![forbid(unsafe_code)]

mod attachment_merge;
pub mod dedupe;
pub mod signature;
pub mod undo;

pub use dedupe::{
    DedupeIndex, completeness_score, dedupe_import_attachments, merge_import_into_base,
    merge_into_base, normalize_title_key, paper_pdf_fingerprints,
};
pub use signature::{
    SaveVerdict, WorkspaceSignatures, decide_entity_save, entity_sha1_hash, entity_signature,
    stable_value, workspace_signatures,
};
pub use undo::{UndoEntry, UndoStack};

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_model::PaperSnapshot;

    #[test]
    fn signature_ignores_timestamps_and_adjudicates_conflicts() {
        let p1: PaperSnapshot = serde_json::from_str(r#"{"id":"p1","title":"A","addedAt":1,"updatedAt":2,"lastReadAt":3}"#).expect("p1");
        let p2: PaperSnapshot = serde_json::from_str(r#"{"id":"p1","title":"A","addedAt":9,"updatedAt":8,"lastReadAt":7}"#).expect("p2");
        assert_eq!(entity_signature(&p1), entity_signature(&p2));
        assert_eq!(decide_entity_save(Some("b"), Some("b"), "b"), SaveVerdict::Skip);
        assert_eq!(decide_entity_save(Some("b"), Some("b"), "local"), SaveVerdict::Write);
        assert_eq!(decide_entity_save(Some("b"), Some("ext"), "b"), SaveVerdict::Skip);
        assert_eq!(decide_entity_save(Some("b"), Some("ext"), "local"), SaveVerdict::Conflict);
    }

    /// 验证规范化DOI匹配及摘要、标签合并。
    #[test]
    fn dedupe_index_matches_doi() {
        let mut existing: PaperSnapshot = serde_json::from_str(
            r#"{"id":"p1","title":"Local First Rust Design","doi":"10.1000/x","tags":["A"]}"#,
        ).expect("p1");
        let incoming: PaperSnapshot = serde_json::from_str(
            r#"{"id":"p2","title":"Different","doi":"https://doi.org/10.1000/X","tags":["B"],"abstract":"Full"}"#,
        ).expect("p2");
        let idx = DedupeIndex::build(std::slice::from_ref(&existing));
        assert_eq!(idx.find_match(&incoming), Some(0));
        merge_into_base(&mut existing, &incoming);
        assert_eq!(existing.abstract_text, "Full");
        assert_eq!(existing.tags, vec!["A", "B"]);
    }
}
