//! LitBoard 领域数据模型与规范化层（零 UI、数据库、网络与文件系统依赖）。

#![forbid(unsafe_code)]

pub mod paper;
pub mod text;
pub mod workspace;

pub use litboard_protocol::{
    AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, CreatorSnapshot,
    FolderSnapshot, JournalRankSnapshot, NoteAssetSnapshot, NoteSnapshot, PaperSnapshot,
    SavedSearchSnapshot, TagColorRecordSnapshot, TextAnchorSnapshot, WorkspaceSnapshot,
};
pub use paper::{
    annotation_fingerprint, assign_citation_keys, attachment_kind_for_file, citation_key_base,
    dedupe_annotations, normalize_paper,
};
pub use text::{
    authors_from_creators, clean_tags, clean_venue, is_noise_tag, normalize_date, normalize_doi,
    normalize_hex64, parse_creator_name, valid_id,
};
pub use workspace::{
    migrate_legacy_paper_notes, normalize_folders, normalize_workspace, project_paper_notes,
};

/// 当前模型 schema 版本（对齐 `js/model.js`）。
pub const SCHEMA_VERSION: u32 = 14;

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_types::PaperId;

    /// 大批同名键保持顺序并跳过已占用后缀。
    #[test]
    fn colliding_keys_scale_and_respect_pins() {
        let paper: PaperSnapshot = serde_json::from_str(r#"{"id":"p1","year":2024}"#).unwrap();
        let mut papers = vec![paper; 5000];
        papers[4999].key = "ANON2024A".into();
        papers[4999].key_pinned = true;
        let start = std::time::Instant::now();
        assign_citation_keys(&mut papers);
        assert_eq!(papers[0].key, "anon2024");
        assert_eq!(papers[1].key, "anon2024b");
        assert_eq!(papers[25].key, "anon2024z");
        assert_eq!(papers[26].key, "anon202427");
        assert_eq!(papers[4998].key, "anon20244999");
        assert_eq!(papers[4999].key, "ANON2024A");
        assert!(start.elapsed().as_secs() < 2, "key assignment took {:?}", start.elapsed());
    }

    #[test]
    fn normalizes_paper_and_assigns_unique_citekeys() {
        let mut p1 = PaperSnapshot {
            id: PaperId::new("p1").expect("id"),
            title: "  ".into(),
            authors: vec!["Smith, Alice".into(), "Open Research Laboratory".into()],
            year: Some(2025),
            venue: "Elsevier".into(),
            doi: "https://doi.org/10.1000/abc".into(),
            tags: vec!["/unread".into(), "★".into(), "Rust".into(), "Rust".into()],
            status: "read".into(),
            rating: 9,
            ..serde_json::from_str(r#"{"id":"p1"}"#).expect("paper")
        };
        normalize_paper(&mut p1);
        assert_eq!(p1.title, "(无标题)");
        assert_eq!(p1.venue, "");
        assert_eq!(p1.doi, "10.1000/abc");
        assert_eq!(p1.tags, vec!["Rust"]);
        assert_eq!(p1.status, "reading");
        assert_eq!(p1.rating, 5);
        assert_eq!(p1.creators.len(), 2);
        assert_eq!(p1.creators[1].name, "Open Research Laboratory");

        let mut p2 = p1.clone();
        p2.id = PaperId::new("p2").expect("id");
        let mut list = vec![p1, p2];
        assign_citation_keys(&mut list);
        assert_eq!(list[0].key, "smith2025");
        assert_eq!(list[1].key, "smith2025a");
        assert_eq!(normalize_doi("DOI: 10.1000/abc"), "10.1000/abc");
    }
}
