//! LitBoard 统一导入层：BibTeX、RIS、CSL-JSON、文件夹扫描与 Zotero 本地库导入。

#![forbid(unsafe_code)]

pub mod folder;
pub mod zotero;

use litboard_citation::{JsonImportPayload, parse_bibtex, parse_json_import, parse_ris};
use litboard_core::{DedupeIndex, merge_into_base};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, assign_citation_keys};
use litboard_types::PaperId;
use std::collections::HashSet;

pub use folder::{FolderScanResult, scan_folder};
pub use zotero::{ZoteroImportStats, import_zotero_sqlite};

/// 批量追加去重导入统计。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BatchImportStats {
    /// 新增文献条数。
    pub added: usize,
    /// 命中重复并合并补缺的条数。
    pub merged: usize,
    /// 是否为整库替换（仅显式备份 JSON）。
    pub replaced_workspace: bool,
}

/// 使用一次建立的全库查重索引批量追加并合并重复文献（增量维护索引且避免重复导入 ID 碰撞）。
pub fn add_papers_deduped(workspace: &mut WorkspaceSnapshot, incoming: Vec<PaperSnapshot>) -> BatchImportStats {
    let mut index = DedupeIndex::build(&workspace.papers);
    let mut used_ids: HashSet<String> = workspace.papers.iter().map(|p| p.id.as_str().to_owned()).collect();
    let mut stats = BatchImportStats::default();
    for mut paper in incoming {
        if let Some(pos) = index.find_match(&paper) {
            merge_into_base(&mut workspace.papers[pos], &paper);
            index.insert(pos, &workspace.papers[pos]);
            stats.merged += 1;
        } else {
            ensure_unique_paper_id(&mut paper, &mut used_ids);
            let pos = workspace.papers.len();
            index.insert(pos, &paper);
            workspace.papers.push(paper);
            stats.added += 1;
        }
    }
    assign_citation_keys(&mut workspace.papers);
    stats
}

/// 若新导入文献 ID 与现有库冲突，则自动分配不碰撞的派生 `PaperId`。
fn ensure_unique_paper_id(paper: &mut PaperSnapshot, used_ids: &mut HashSet<String>) {
    if used_ids.insert(paper.id.as_str().to_owned()) {
        return;
    }
    let base = paper.id.as_str().to_owned();
    let mut seq = 2usize;
    loop {
        let candidate = format!("{base}_{seq}");
        if used_ids.insert(candidate.clone()) {
            if let Ok(next_id) = PaperId::new(candidate) {
                paper.id = next_id;
            }
            return;
        }
        seq += 1;
    }
}

/// 从 BibTeX 文本去重导入到工作区。
pub fn import_bibtex(workspace: &mut WorkspaceSnapshot, text: &str) -> BatchImportStats {
    add_papers_deduped(workspace, parse_bibtex(text))
}

/// 从 RIS 文本去重导入到工作区。
pub fn import_ris(workspace: &mut WorkspaceSnapshot, text: &str) -> BatchImportStats {
    add_papers_deduped(workspace, parse_ris(text))
}

/// 从 CSL-JSON（追加去重）或整库备份 JSON（替换工作区）导入。
pub fn import_json(workspace: &mut WorkspaceSnapshot, text: &str) -> Result<BatchImportStats, String> {
    match parse_json_import(text)? {
        JsonImportPayload::AppendPapers(papers) => Ok(add_papers_deduped(workspace, papers)),
        JsonImportPayload::ReplaceWorkspace(next) => {
            let count = next.papers.len();
            *workspace = next;
            Ok(BatchImportStats { added: count, merged: 0, replaced_workspace: true })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn imports_bibtex_ris_csl_folder_and_zotero_idempotently() {
        let mut ws = WorkspaceSnapshot {
            papers: vec![], notes: vec![], folders: vec![], saved_searches: vec![],
            tag_colors: BTreeMap::new(), tag_color_records: vec![],
        };
        let s1 = import_bibtex(&mut ws, r#"@article{a2025, title={Hello Rust}, author={Li, Bo}, year={2025}, doi={10.1000/z}}"#);
        assert_eq!(s1.added, 1);
        let s2 = import_ris(&mut ws, "TY  - JOUR\nTI  - Hello Rust\nDO  - 10.1000/z\nAB  - Enriched\nER  - ");
        assert_eq!(s2.merged, 1);
        assert_eq!(ws.papers[0].abstract_text, "Enriched");

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-imp-{stamp}"));
        fs::create_dir_all(dir.join("sub")).expect("mkdir");
        fs::write(dir.join("sub").join("sample_paper.pdf"), b"%PDF-1.4 content").expect("pdf");
        let scanned = scan_folder(&dir, 1700000000000).expect("scan");
        assert_eq!(scanned.folders.len(), 1);
        assert_eq!(scanned.papers.len(), 1);

        let zdb = dir.join("zotero.sqlite");
        let conn = Connection::open(&zdb).expect("zdb");
        conn.execute_batch(
            "CREATE TABLE itemTypes(itemTypeID INT, typeName TEXT);
             CREATE TABLE items(itemID INT, itemTypeID INT, key TEXT);
             CREATE TABLE deletedItems(itemID INT);
             CREATE TABLE fields(fieldID INT, fieldName TEXT);
             CREATE TABLE itemDataValues(valueID INT, value TEXT);
             CREATE TABLE itemData(itemID INT, fieldID INT, valueID INT);
             CREATE TABLE creators(creatorID INT, firstName TEXT, lastName TEXT, fieldMode INT);
             CREATE TABLE itemCreators(itemID INT, creatorID INT, orderIndex INT);
             INSERT INTO itemTypes VALUES(1, 'journalArticle');
             INSERT INTO items VALUES(10, 1, 'ZKEY0001');
             INSERT INTO fields VALUES(1, 'title'), (2, 'DOI');
             INSERT INTO itemDataValues VALUES(1, 'Zotero Imported Paper'), (2, '10.1000/zot');
             INSERT INTO itemData VALUES(10, 1, 1), (10, 2, 2);
             INSERT INTO creators VALUES(1, 'Ada', 'Lovelace', 0);
             INSERT INTO itemCreators VALUES(10, 1, 0);",
        ).expect("seed zotero");
        drop(conn);
        let z1 = import_zotero_sqlite(&zdb, "zotero:1", &mut ws, 1700000001000).expect("z1");
        assert_eq!(z1.added, 1);
        ws.papers.last_mut().expect("p").title = "Local Edited Title".into();
        let z2 = import_zotero_sqlite(&zdb, "zotero:1", &mut ws, 1700000002000).expect("z2");
        assert_eq!(z2.enriched, 1);
        assert_eq!(ws.papers.last().expect("p").title, "Local Edited Title");
        let _ = fs::remove_dir_all(&dir);
    }
}
