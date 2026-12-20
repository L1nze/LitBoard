//! 对齐 `js/model.js` 的工作区归一化与旧字段投影规则（阶段 0 对拍）。

use litboard_protocol::{
    AttachmentSnapshot, CreatorSnapshot, FolderSnapshot, NoteSnapshot, PaperSnapshot,
    WorkspaceSnapshot,
};
use litboard_types::AttachmentId;
use std::collections::{BTreeMap, HashMap, HashSet};

const ORG_HINTS: &[&str] = &[
    "university", "institute", "institut", "college", "academy", "hospital", "corporation",
    "company", "association", "society", "committee", "commission", "organization", "organisation",
    "consortium", "department", "division", "group", "center", "centre", "laborator", "council",
    "bureau", "agency", "foundation", "press", "大学", "学院", "研究院", "研究所", "协会",
    "委员会", "学会", "公司", "集团", "中心", "医院", "出版社", "实验室",
];

/// 判断无逗号多词名称是否命中机构名线索。
fn looks_like_org(value: &str) -> bool {
    let lower = value.to_lowercase();
    ORG_HINTS.iter().any(|hint| lower.contains(hint))
        || lower.split_whitespace().any(|w| matches!(w, "inc" | "ltd" | "llc"))
}

/// 将旧版作者姓名字符串解析为结构化创作者。
fn parse_creator_name(raw: &str) -> Option<CreatorSnapshot> {
    let trimmed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return None;
    }
    if let Some((family, rest)) = trimmed.split_once(',') {
        let fam = family.trim().to_owned();
        let giv = rest.replace(',', " ").split_whitespace().collect::<Vec<_>>().join(" ");
        return Some(if fam.is_empty() {
            CreatorSnapshot { creator_type: "author".into(), family: "".into(), given: "".into(), name: giv }
        } else {
            CreatorSnapshot { creator_type: "author".into(), family: fam, given: giv, name: "".into() }
        });
    }
    let tokens: Vec<&str> = trimmed.split(' ').collect();
    if tokens.len() == 1 {
        return Some(CreatorSnapshot { creator_type: "author".into(), family: trimmed, given: "".into(), name: "".into() });
    }
    if looks_like_org(&trimmed) {
        return Some(CreatorSnapshot { creator_type: "author".into(), family: "".into(), given: "".into(), name: trimmed });
    }
    let family = tokens.last().copied().unwrap_or_default().to_owned();
    let given = tokens[..tokens.len() - 1].join(" ");
    Some(CreatorSnapshot { creator_type: "author".into(), family, given, name: "".into() })
}

/// 将创作者列表中 author 角色投影为兼容 authors 数组。
fn authors_from_creators(creators: &[CreatorSnapshot]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for creator in creators.iter().filter(|c| c.creator_type == "author") {
        let display = if !creator.name.is_empty() {
            creator.name.clone()
        } else if !creator.family.is_empty() && !creator.given.is_empty() {
            format!("{}, {}", creator.family, creator.given)
        } else if !creator.family.is_empty() {
            creator.family.clone()
        } else {
            creator.given.clone()
        };
        if !display.is_empty() && seen.insert(display.clone()) {
            out.push(display);
        }
    }
    out
}

/// 为旧版单 PDF 字段补齐主 PDF 附件并同步投影字段。
fn normalize_paper_attachments(paper: &mut PaperSnapshot) {
    let has_legacy = !paper.pdf_path.is_empty()
        || !paper.pdf_file_name.is_empty()
        || !paper.pdf_fingerprint.is_empty()
        || !paper.pdf_cloud_name.is_empty();
    let has_pdf = paper.attachments.iter().any(|att| att.kind == "pdf");
    if has_legacy && !has_pdf {
        let id = AttachmentId::new(format!("att_legacy_{}", paper.id.as_str()))
            .expect("non-empty legacy attachment id");
        paper.attachments.insert(0, AttachmentSnapshot {
            id, kind: "pdf".into(), file_name: paper.pdf_file_name.clone(),
            path: paper.pdf_path.clone(), fingerprint: paper.pdf_fingerprint.clone(),
            cloud_name: paper.pdf_cloud_name.clone(), sync_signature: paper.pdf_sync_signature.clone(),
            source_library_id: paper.source_library_id.clone(), zotero_key: None,
            cloud_hash: None, cloud_size: None, added_at: paper.added_at,
        });
    }
    if let Some(primary) = paper.attachments.iter().find(|att| att.kind == "pdf") {
        paper.pdf_file_name = primary.file_name.clone();
        paper.pdf_path = primary.path.clone();
        paper.pdf_fingerprint = primary.fingerprint.clone();
        paper.pdf_cloud_name = primary.cloud_name.clone();
        paper.pdf_sync_signature = primary.sync_signature.clone();
    }
}

/// 归一化单篇文献的旧字段、创作者、日期与批注排序。
fn normalize_paper(paper: &mut PaperSnapshot, active_folders: &HashSet<&str>) {
    if paper.status == "read" {
        paper.status = "reading".to_owned();
    }
    normalize_paper_attachments(paper);
    if paper.creators.is_empty() && !paper.authors.is_empty() {
        paper.creators = paper.authors.iter().filter_map(|a| parse_creator_name(a)).collect();
    }
    if !paper.creators.is_empty() {
        paper.authors = authors_from_creators(&paper.creators);
    }
    if paper.date.is_empty()
        && let Some(year) = paper.year
        && (1000..=3000).contains(&year)
    {
        paper.date = year.to_string();
    }
    let primary_id = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str().to_owned());
    for ann in &mut paper.pdf_annotations {
        if ann.attachment_id.is_empty() && let Some(ref pid) = primary_id {
            ann.attachment_id = pid.clone();
        }
        if ann.source_library_id.is_none() && !paper.source_library_id.is_empty() {
            ann.source_library_id = Some(paper.source_library_id.clone());
        }
    }
    paper.pdf_annotations.sort_by_key(|a| (a.position.page_index.unwrap_or(-1), a.created_at));
    paper.folder_ids.retain(|fid| active_folders.contains(fid.as_str()));
    paper.related_ids.retain(|rid| rid != paper.id.as_str());
}

/// 迁移旧 `paper.notes` 到顶层笔记集合（与 `migrateLegacyPaperNotes` 一致）。
fn migrate_legacy_paper_notes(papers: &mut [PaperSnapshot], notes: &mut Vec<NoteSnapshot>) {
    let mut papers_with_notes: HashSet<String> = notes
        .iter().filter(|n| !n.paper_id.is_empty()).map(|n| n.paper_id.clone()).collect();
    for paper in papers.iter_mut() {
        if paper.notes.trim().is_empty() {
            continue;
        }
        if !papers_with_notes.contains(paper.id.as_str()) {
            let pid = paper.id.as_str().to_owned();
            papers_with_notes.insert(pid.clone());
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

/// 按每篇文献首条未删除笔记的内容反投影 `paper.notes`。
fn project_paper_notes(papers: &mut [PaperSnapshot], notes: &[NoteSnapshot]) {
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

/// 清理目录的悬空父引用与任意长度环引用（对齐 `js/model.js`）。
fn normalize_folders(folders: &mut [FolderSnapshot]) {
    let ids: HashSet<String> = folders.iter().map(|f| f.id.clone()).collect();
    for folder in folders.iter_mut() {
        if folder.parent_id == folder.id || (!folder.parent_id.is_empty() && !ids.contains(&folder.parent_id)) {
            folder.parent_id.clear();
        }
    }
    for idx in 0..folders.len() {
        let mut visited = HashSet::new();
        let mut current = Some(idx);
        while let Some(pos) = current {
            let parent = folders[pos].parent_id.as_str();
            if parent.is_empty() {
                break;
            }
            if !visited.insert(folders[pos].id.as_str()) {
                folders[idx].parent_id.clear();
                break;
            }
            current = folders.iter().position(|f| f.id == parent);
        }
    }
}

/// 完成工作区级归一化，生成与 `db.loadState()` 同构的快照。
pub fn finalize_workspace(mut snapshot: WorkspaceSnapshot) -> WorkspaceSnapshot {
    normalize_folders(&mut snapshot.folders);
    let active_folders: HashSet<&str> = snapshot
        .folders.iter().filter(|f| f.deleted_at.is_none()).map(|f| f.id.as_str()).collect();
    for paper in &mut snapshot.papers {
        normalize_paper(paper, &active_folders);
    }
    migrate_legacy_paper_notes(&mut snapshot.papers, &mut snapshot.notes);
    project_paper_notes(&mut snapshot.papers, &snapshot.notes);
    let mut tag_colors = BTreeMap::new();
    for record in &snapshot.tag_color_records {
        if record.deleted_at.is_none() && !record.color.is_empty() {
            tag_colors.insert(record.tag.clone(), record.color.clone());
        }
    }
    snapshot.tag_colors = tag_colors;
    snapshot
}
