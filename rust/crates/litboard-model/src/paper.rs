//! 文献、附件、批注规范化与引用键分配（对齐 `js/model.js`）。

use crate::text::{
    authors_from_creators, clean_tags, clean_venue, normalize_date, normalize_doi, normalize_hex64,
    parse_creator_name, valid_id,
};
use litboard_protocol::{AnnotationSnapshot, AttachmentSnapshot, PaperSnapshot};
use litboard_types::AttachmentId;
use std::collections::{HashMap, HashSet};

const VALID_ENTRY_TYPES: &[&str] = &[
    "article", "inproceedings", "book", "incollection", "phdthesis", "mastersthesis", "report",
    "newspaper", "webpage", "preprint", "patent", "misc",
];

/// 按文件扩展名推断附件类型。
pub fn attachment_kind_for_file(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pdf") { "pdf" } else if lower.ends_with(".epub") { "epub" } else { "other" }
}

/// 计算批注内容指纹（页码/CFI + 取整矩形 + 摘录前缀），供去重合并使用。
pub fn annotation_fingerprint(ann: &AnnotationSnapshot) -> String {
    let prefix: String = ann.text.chars().take(64).collect();
    if ann.position.page_index.is_none() && ann.position.rects.is_empty() && let Some(cfi) = &ann.position.cfi {
        let short_cfi: String = cfi.chars().take(200).collect();
        return format!("{}|cfi|{}|{}", ann.kind, short_cfi, prefix);
    }
    let page = ann.position.page_index.map(|p| p.to_string()).unwrap_or_default();
    let rects = ann.position.rects.iter()
        .map(|r| format!("{},{},{},{}", r[0].round() as i64, r[1].round() as i64, r[2].round() as i64, r[3].round() as i64))
        .collect::<Vec<_>>().join(";");
    format!("{}|{}|{}|{}", ann.kind, page, rects, prefix)
}

/// 同指纹批注去重（保留首次出现者）。
pub fn dedupe_annotations(list: Vec<AnnotationSnapshot>) -> Vec<AnnotationSnapshot> {
    let mut seen = HashSet::new();
    list.into_iter().filter(|ann| {
        let fp = annotation_fingerprint(ann);
        fp.is_empty() || seen.insert(fp)
    }).collect()
}

/// 规范化单篇文献的全部字段、多附件投影与批注排序。
pub fn normalize_paper(paper: &mut PaperSnapshot) {
    let entry = paper.entry_type.trim().to_ascii_lowercase();
    if VALID_ENTRY_TYPES.contains(&entry.as_str()) {
        paper.entry_type = entry;
    } else {
        if paper.source_type.trim().is_empty() && !entry.is_empty() {
            paper.source_type = entry;
        }
        paper.entry_type = "misc".to_owned();
    }
    if paper.title.trim().is_empty() {
        paper.title = "(无标题)".to_owned();
    } else {
        paper.title = paper.title.trim().to_owned();
    }
    paper.status = match paper.status.as_str() {
        "read" | "reading" => "reading".to_owned(),
        _ => "unread".to_owned(),
    };
    paper.rating = paper.rating.clamp(0, 5);
    paper.venue = clean_venue(&paper.venue);
    paper.doi = normalize_doi(&paper.doi);
    paper.tags = clean_tags(&paper.tags);
    normalize_paper_creators_and_dates(paper);
    normalize_paper_attachments_and_annotations(paper);
}

/// 同步创作者与作者投影、日期与年份投影。
fn normalize_paper_creators_and_dates(paper: &mut PaperSnapshot) {
    if paper.creators.is_empty() && !paper.authors.is_empty() {
        paper.creators = paper.authors.iter().filter_map(|a| parse_creator_name(a)).collect();
    }
    if !paper.creators.is_empty() {
        paper.authors = authors_from_creators(&paper.creators);
    }
    let norm_date = normalize_date(&paper.date);
    if !norm_date.is_empty() {
        paper.year = norm_date[..4].parse::<i64>().ok();
        paper.date = norm_date;
    } else if let Some(y) = paper.year && (1000..=3000).contains(&y) {
        paper.date = y.to_string();
    } else {
        paper.date.clear();
        paper.year = None;
    }
    paper.access_date = normalize_date(&paper.access_date);
}

/// 同步多附件投影与批注包围盒/排序。
fn normalize_paper_attachments_and_annotations(paper: &mut PaperSnapshot) {
    let has_legacy = !paper.pdf_path.is_empty() || !paper.pdf_file_name.is_empty()
        || !paper.pdf_fingerprint.is_empty() || !paper.pdf_cloud_name.is_empty();
    let has_pdf = paper.attachments.iter().any(|a| a.kind == "pdf");
    if has_legacy && !has_pdf {
        let id = AttachmentId::new(format!("att_legacy_{}", paper.id.as_str())).expect("att id");
        paper.attachments.insert(0, AttachmentSnapshot {
            id, kind: "pdf".into(), file_name: paper.pdf_file_name.clone(), path: paper.pdf_path.clone(),
            fingerprint: normalize_hex64(&paper.pdf_fingerprint), cloud_name: paper.pdf_cloud_name.clone(),
            sync_signature: paper.pdf_sync_signature.clone(), source_library_id: paper.source_library_id.clone(),
            zotero_key: None, cloud_hash: None, cloud_size: None, added_at: paper.added_at,
        });
    }
    if let Some(primary) = paper.attachments.iter().find(|a| a.kind == "pdf") {
        paper.pdf_file_name = primary.file_name.clone();
        paper.pdf_path = primary.path.clone();
        paper.pdf_fingerprint = primary.fingerprint.clone();
        paper.pdf_cloud_name = primary.cloud_name.clone();
        paper.pdf_sync_signature = primary.sync_signature.clone();
    }
    let primary_id = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str().to_owned());
    for ann in &mut paper.pdf_annotations {
        normalize_single_annotation(ann, primary_id.as_deref(), &paper.source_library_id);
    }
    paper.pdf_annotations.sort_by_key(|a| (a.position.page_index.unwrap_or(-1), a.created_at));
}

/// 规范化单条批注的附件归属、手写包围盒与来源库。
fn normalize_single_annotation(ann: &mut AnnotationSnapshot, primary_id: Option<&str>, paper_src: &str) {
    if !ann.has_unresolved_source() && ann.attachment_id.is_empty() && let Some(pid) = primary_id {
        ann.attachment_id = pid.to_owned();
    }
    if ann.source_library_id.is_none() && !paper_src.is_empty() {
        ann.source_library_id = Some(paper_src.to_owned());
    }
    if ann.kind == "ink" && ann.position.rects.is_empty() && let Some(pts) = &ann.position.points && !pts.is_empty() {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &[x, y] in pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        ann.position.rects.push([min_x, min_y, max_x, max_y]);
    }
}

/// 生成 ASCII 安全的默认引用键前缀（第一作者姓氏 + 年份）。
pub fn citation_key_base(paper: &PaperSnapshot) -> String {
    let first = paper.authors.first().map(String::as_str).unwrap_or("");
    let family = if first.is_empty() {
        "anon"
    } else if let Some((f, _)) = first.split_once(',') {
        f.trim()
    } else {
        first.split_whitespace().last().unwrap_or("anon")
    };
    let ascii: String = family.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    let stem = if ascii.is_empty() { "anon" } else { &ascii };
    match paper.year {
        Some(y) if (1000..=3000).contains(&y) => format!("{stem}{y}"),
        _ => format!("{stem}nodate"),
    }
}

/// 按 v8 规则分配稳定引用键（钉住优先 → 既有保留 → 冲突加 a/b 后缀）。
pub fn assign_citation_keys(papers: &mut [PaperSnapshot]) {
    let mut used = HashSet::with_capacity(papers.len());
    let mut next_suffix = HashMap::new();
    let mut reserved = vec![false; papers.len()];
    for (i, p) in papers.iter_mut().enumerate() {
        let k = p.key.trim().to_owned();
        if p.key_pinned && !k.is_empty() && used.insert(k.to_ascii_lowercase()) {
            p.key = k;
            reserved[i] = true;
        }
    }
    for (i, p) in papers.iter_mut().enumerate() {
        if reserved[i] {
            continue;
        }
        let existing = p.key.trim().to_owned();
        if !existing.is_empty() && used.insert(existing.to_ascii_lowercase()) {
            p.key = existing;
            continue;
        }
        let base = citation_key_base(p);
        let next = next_suffix.entry(base.clone()).or_default();
        p.key = next_available_key(&base, next, &mut used);
    }
}

/// 同一前缀从上次命中后的序号开始查找。
fn next_available_key(base: &str, next: &mut usize, used: &mut HashSet<String>) -> String {
    loop {
        let suffix = *next;
        *next += 1;
        let key = match suffix {
            0 => base.to_owned(),
            1..=26 => format!("{base}{}", (b'a' + (suffix - 1) as u8) as char),
            _ => format!("{base}{suffix}"),
        };
        if used.insert(key.clone()) { return key; }
    }
}

/// 过滤文献上的悬空目录 ID 与自关联 ID。
pub fn filter_paper_links(paper: &mut PaperSnapshot, active_folders: &HashSet<&str>) {
    paper.folder_ids.retain(|fid| valid_id(fid) && active_folders.contains(fid.as_str()));
    paper.related_ids.retain(|rid| valid_id(rid) && rid != paper.id.as_str());
}
