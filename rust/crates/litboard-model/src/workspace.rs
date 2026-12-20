//! 工作区级归一化、目录破环与笔记迁移投影（对齐 `LitModel.normalizeWorkspace`）。

use crate::paper::{assign_citation_keys, filter_paper_links, normalize_paper};
use crate::text::valid_id;
use litboard_protocol::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, WorkspaceSnapshot,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// 清理目录的非法 ID、悬空父引用与任意长度环引用。
pub fn normalize_folders(folders: &mut Vec<FolderSnapshot>) {
    let mut seen = HashSet::new();
    folders.retain(|f| valid_id(&f.id) && !f.name.trim().is_empty() && seen.insert(f.id.clone()));
    let ids: HashSet<String> = folders.iter().map(|f| f.id.clone()).collect();
    for f in folders.iter_mut() {
        f.name = f.name.trim().chars().take(80).collect();
        if f.parent_id == f.id || (!f.parent_id.is_empty() && !ids.contains(&f.parent_id)) {
            f.parent_id.clear();
        }
    }
    for idx in 0..folders.len() {
        let mut visited = HashSet::new();
        let mut cur = Some(idx);
        while let Some(pos) = cur {
            let parent = folders[pos].parent_id.as_str();
            if parent.is_empty() {
                break;
            }
            if !visited.insert(folders[pos].id.as_str()) {
                folders[idx].parent_id.clear();
                break;
            }
            cur = folders.iter().position(|f| f.id == parent);
        }
    }
}

/// 将旧 `paper.notes` 文本迁移为确定性 ID `nlegacy_<paperId>` 独立笔记。
pub fn migrate_legacy_paper_notes(papers: &mut [PaperSnapshot], notes: &mut Vec<NoteSnapshot>) {
    let mut has_notes: HashSet<String> = notes
        .iter().filter(|n| !n.paper_id.is_empty()).map(|n| n.paper_id.clone()).collect();
    for paper in papers.iter_mut() {
        if paper.notes.trim().is_empty() {
            continue;
        }
        if !has_notes.contains(paper.id.as_str()) {
            let pid = paper.id.as_str().to_owned();
            has_notes.insert(pid.clone());
            notes.push(NoteSnapshot {
                id: format!("nlegacy_{pid}"), paper_id: pid, source_library_id: None,
                zotero_key: None, title: String::new(), content: paper.notes.clone(),
                format: "markdown".into(), source_markdown: None, source_html: None,
                source_meta: None, assets: None, created_at: paper.added_at,
                updated_at: paper.updated_at, deleted_at: None,
            });
        }
        paper.notes.clear();
    }
}

/// 按每篇文献首条未删除笔记反投影 `paper.notes`。
pub fn project_paper_notes(papers: &mut [PaperSnapshot], notes: &[NoteSnapshot]) {
    let mut first_by_paper: HashMap<&str, (i64, &str)> = HashMap::new();
    for note in notes.iter().filter(|n| n.deleted_at.is_none() && !n.paper_id.is_empty()) {
        let entry = first_by_paper.entry(note.paper_id.as_str()).or_insert((note.created_at, note.content.as_str()));
        if note.created_at < entry.0 {
            *entry = (note.created_at, note.content.as_str());
        }
    }
    for paper in papers.iter_mut() {
        paper.notes = first_by_paper.get(paper.id.as_str()).map(|(_, c)| (*c).to_owned()).unwrap_or_default();
    }
}

/// 完整工作区归一化（幂等，输出与 `LitModel.normalizeWorkspace` 同构）。
pub fn normalize_workspace(mut ws: WorkspaceSnapshot) -> WorkspaceSnapshot {
    normalize_folders(&mut ws.folders);
    let active_folders: HashSet<&str> = ws.folders.iter().filter(|f| f.deleted_at.is_none()).map(|f| f.id.as_str()).collect();
    for paper in &mut ws.papers {
        normalize_paper(paper);
        filter_paper_links(paper, &active_folders);
    }
    assign_citation_keys(&mut ws.papers);
    migrate_legacy_paper_notes(&mut ws.papers, &mut ws.notes);
    project_paper_notes(&mut ws.papers, &ws.notes);
    ws.saved_searches.retain(|s| !s.name.trim().is_empty() && !s.query.trim().is_empty());
    let mut existing_tags: HashSet<String> =
        ws.tag_color_records.iter().map(|r| r.tag.clone()).collect();
    for (tag, color) in &ws.tag_colors {
        if !tag.trim().is_empty() && !color.trim().is_empty() && existing_tags.insert(tag.clone()) {
            ws.tag_color_records.push(TagColorRecordSnapshot {
                tag: tag.clone(),
                color: color.trim().to_ascii_lowercase(),
                updated_at: 0,
                deleted_at: None,
            });
        }
    }
    let mut tag_colors = BTreeMap::new();
    for rec in &ws.tag_color_records {
        if rec.deleted_at.is_none() && !rec.color.is_empty() {
            tag_colors.insert(rec.tag.clone(), rec.color.to_ascii_lowercase());
        }
    }
    ws.tag_colors = tag_colors;
    ws
}
