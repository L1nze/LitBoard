//! LitBoard 统一导入层：BibTeX、RIS、CSL-JSON、文件夹扫描与 Zotero 本地库导入。

#![forbid(unsafe_code)]

mod bibtex;
pub mod folder;
pub mod zotero;

use litboard_citation::{JsonImportPayload, parse_json_import, parse_ris};
use litboard_core::{DedupeIndex, dedupe_import_attachments, merge_import_into_base};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, assign_citation_keys};
use litboard_types::PaperId;
use std::collections::{HashSet, hash_map::RandomState};
use std::hash::BuildHasher;
use std::time::{SystemTime, UNIX_EPOCH};

pub use bibtex::{decode_bibtex, decode_import_text, import_bibtex_into_folder, import_references_into_folder};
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

/// 批量追加可信快照并查重补缺。
pub fn add_papers_deduped(workspace: &mut WorkspaceSnapshot, incoming: Vec<PaperSnapshot>) -> BatchImportStats {
    append_deduped(workspace, incoming, false)
}

/// 题录解析标识仅用于解析，新增时分配持久身份。
fn add_references_deduped(workspace: &mut WorkspaceSnapshot, incoming: Vec<PaperSnapshot>) -> BatchImportStats {
    append_deduped(workspace, incoming, true)
}

/// 使用增量查重索引，保留命中条目的身份。
fn append_deduped(workspace: &mut WorkspaceSnapshot, incoming: Vec<PaperSnapshot>, references: bool) -> BatchImportStats {
    let mut index = DedupeIndex::build(&workspace.papers);
    let mut used_ids: HashSet<String> = workspace.papers.iter().map(|p| p.id.as_str().to_owned()).collect();
    let mut stats = BatchImportStats::default();
    for mut paper in incoming {
        if let Some(pos) = index.find_match(&paper) {
            merge_import_into_base(&mut workspace.papers[pos], &paper);
            index.insert(pos, &workspace.papers[pos]);
            stats.merged += 1;
        } else {
            if references {
                paper.id = fresh_reference_id(&mut used_ids);
            } else {
                ensure_unique_paper_id(&mut paper, &mut used_ids);
            }
            dedupe_import_attachments(&mut paper);
            let pos = workspace.papers.len();
            index.insert(pos, &paper);
            workspace.papers.push(paper);
            stats.added += 1;
        }
    }
    assign_citation_keys(&mut workspace.papers);
    stats
}

/// 混合随机种子与时钟生成跨设备低碰撞标识。
fn fresh_reference_id(used: &mut HashSet<String>) -> PaperId {
    loop {
        let seed = RandomState::new();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let first = seed.hash_one((nanos, 0u8));
        let second = seed.hash_one((nanos, 1u8));
        let candidate = format!("p_ref_{first:016x}{second:016x}");
        if used.insert(candidate.clone()) {
            return PaperId::new(candidate).expect("reference id");
        }
    }
}

/// 为冲突的可信快照分配不碰撞的派生标识。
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
    import_bibtex_into_folder(workspace, text, None)
}

/// 从 RIS 文本去重导入到工作区。
pub fn import_ris(workspace: &mut WorkspaceSnapshot, text: &str) -> BatchImportStats {
    add_references_deduped(workspace, parse_ris(text))
}

/// 从 CSL-JSON（追加去重）或整库备份 JSON（替换工作区）导入。
pub fn import_json(workspace: &mut WorkspaceSnapshot, text: &str) -> Result<BatchImportStats, String> {
    match parse_json_import(text)? {
        JsonImportPayload::AppendPapers(papers) => Ok(add_references_deduped(workspace, papers)),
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
