//! LitBoard 版本化查询 AST 与智能文件夹匹配器（零 UI、数据库与文件系统依赖）。

#![forbid(unsafe_code)]

pub mod ast;
mod entity;
mod lexer;
pub mod matcher;
mod object_match;
mod parser;
mod query_fields;
mod rank;
mod text;

pub use ast::{CmpOp, QUERY_AST_VERSION, QueryAst, QueryError, QueryExpr, SubCond, parse_query};
pub use entity::{QueryEntity, matches_entity_query, matches_topic_note};
pub use matcher::{QueryContext, matches_query};
pub use rank::{plain_score, plain_terms};
pub use text::QueryRegex;

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_model::{FolderSnapshot, NoteSnapshot, PaperSnapshot};

    #[test]
    fn ann_and_note_groups_require_same_object_match() {
        let paper: PaperSnapshot = serde_json::from_str(r##"{
            "id":"p1","title":"Rust","year":2025,"folderIds":["f_child"],"tags":["Rust"],
            "pdfAnnotations":[
                {"id":"a1","type":"highlight","color":"#ffd400","text":"quantum","comment":"","position":{"pageIndex":0,"rects":[[0,0,1,1]]},"createdAt":1,"updatedAt":1},
                {"id":"a2","type":"highlight","color":"#42a5f5","text":"other","comment":"review","position":{"pageIndex":1,"rects":[[0,0,1,1]]},"createdAt":2,"updatedAt":2}
            ]
        }"##).expect("paper");
        let folders = vec![
            FolderSnapshot { id: "f_root".into(), name: "Root".into(), parent_id: "".into(), sort_index: 0, updated_at: 1, deleted_at: None },
            FolderSnapshot { id: "f_child".into(), name: "Child".into(), parent_id: "f_root".into(), sort_index: 1, updated_at: 1, deleted_at: None },
        ];
        let notes = vec![
            NoteSnapshot { id: "n1".into(), paper_id: "p1".into(), source_library_id: None, zotero_key: None, title: "方法".into(), content: "材料分析".into(), format: "markdown".into(), source_markdown: None, source_html: None, source_meta: None, assets: None, created_at: 1, updated_at: 1, deleted_at: None },
            NoteSnapshot { id: "n2".into(), paper_id: "p1".into(), source_library_id: None, zotero_key: None, title: "讨论".into(), content: "第二条独立笔记关键词".into(), format: "markdown".into(), source_markdown: None, source_html: None, source_meta: None, assets: None, created_at: 2, updated_at: 2, deleted_at: None },
        ];
        let ctx = QueryContext { folders: &folders, notes: &notes };
        assert!(matches_query(&parse_query(r#"ann(text:quantum color:#ffd400) folder:"Root" year>=2024"#).expect("ast"), &paper, &ctx));
        assert!(!matches_query(&parse_query("ann(text:quantum color:#42a5f5)").expect("ast"), &paper, &ctx));
        assert!(matches_query(&parse_query("ann(text:quantum !color:#42a5f5)").expect("ast"), &paper, &ctx));
        assert!(!matches_query(&parse_query("ann(text:quantum !color:#ffd400)").expect("ast"), &paper, &ctx));
        assert!(matches_query(&parse_query("note(title:方法 材料)").expect("ast"), &paper, &ctx));
        assert!(!matches_query(&parse_query("note(title:方法 不存在)").expect("ast"), &paper, &ctx));
        assert!(matches_query(&parse_query("第二条独立笔记关键词").expect("ast"), &paper, &ctx));
        assert!(matches_query(&parse_query("notes:第二条独立笔记关键词").expect("ast"), &paper, &ctx));
    }
}
