//! 文献去重索引（指纹 → DOI → 规范化标题）与重复组合并（对齐 `js/dedupe.js`）。

use litboard_model::{PaperSnapshot, dedupe_annotations, normalize_doi, normalize_hex64};
use std::collections::{HashMap, HashSet};

/// 一次建成的全库查重索引（指纹 → DOI → 规范化标题）。
#[derive(Debug, Default)]
pub struct DedupeIndex {
    by_fingerprint: HashMap<String, usize>,
    by_doi: HashMap<String, usize>,
    by_title: HashMap<String, usize>,
}

impl DedupeIndex {
    /// 基于现有文献列表一次性构建全库查重索引。
    pub fn build(papers: &[PaperSnapshot]) -> Self {
        let mut idx = Self::default();
        for (pos, paper) in papers.iter().enumerate() {
            idx.insert(pos, paper);
        }
        idx
    }

    /// 增量登记单条活跃文献的指纹、DOI 与规范化标题（O(1) 更新，免全库重建）。
    pub fn insert(&mut self, pos: usize, paper: &PaperSnapshot) {
        if paper.deleted_at.is_some() {
            return;
        }
        for fp in paper_pdf_fingerprints(paper) {
            self.by_fingerprint.entry(fp).or_insert(pos);
        }
        let doi = normalize_doi(&paper.doi).to_ascii_lowercase();
        if !doi.is_empty() {
            self.by_doi.entry(doi).or_insert(pos);
        }
        let title = normalize_title_key(&paper.title);
        if !title.is_empty() {
            self.by_title.entry(title).or_insert(pos);
        }
    }

    /// 按「PDF 指纹 → DOI → 规范化标题」优先级查找已有重复条目下标。
    pub fn find_match(&self, candidate: &PaperSnapshot) -> Option<usize> {
        for fp in paper_pdf_fingerprints(candidate) {
            if let Some(&pos) = self.by_fingerprint.get(&fp) {
                return Some(pos);
            }
        }
        let doi = normalize_doi(&candidate.doi).to_ascii_lowercase();
        if !doi.is_empty() && let Some(&pos) = self.by_doi.get(&doi) {
            return Some(pos);
        }
        let title = normalize_title_key(&candidate.title);
        if !title.is_empty() && let Some(&pos) = self.by_title.get(&title) {
            return Some(pos);
        }
        None
    }
}

/// 收集文献主 PDF 与附件列表中的全部合法 SHA-256 指纹。
pub fn paper_pdf_fingerprints(paper: &PaperSnapshot) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let fp = normalize_hex64(raw);
        if !fp.is_empty() && seen.insert(fp.clone()) {
            out.push(fp);
        }
    };
    push(&paper.pdf_fingerprint);
    for att in &paper.attachments {
        if att.kind == "pdf" {
            push(&att.fingerprint);
        }
    }
    out
}

/// 规范化标题用于查重匹配（忽略大小写与标点空白）。
pub fn normalize_title_key(title: &str) -> String {
    let key: String = title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if key.chars().count() < 6 { String::new() } else { key }
}

/// 评估条目元数据完整度分数，合并时优先保留信息最全者。
pub fn completeness_score(p: &PaperSnapshot) -> usize {
    let texts = [
        &p.doi, &p.abstract_text, &p.venue, &p.url, &p.oa_url, &p.openalex_id, &p.pdf_path,
        &p.pdf_fingerprint, &p.key, &p.volume, &p.pages,
    ];
    let mut score = texts.iter().filter(|s| !s.is_empty()).count();
    score += usize::from(p.year.is_some());
    score += usize::from(p.citations.is_some());
    score += p.authors.len().min(3);
    if !p.notes.is_empty() {
        score += 2;
    }
    score
}

/// 将重复条目合并到基准条目（补缺文本、并集标签/目录/附件/批注、取最远进度与最高评分）。
pub fn merge_into_base(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    fill_if_empty(&mut base.doi, &incoming.doi);
    fill_if_empty(&mut base.venue, &incoming.venue);
    fill_if_empty(&mut base.abstract_text, &incoming.abstract_text);
    fill_if_empty(&mut base.url, &incoming.url);
    fill_if_empty(&mut base.volume, &incoming.volume);
    fill_if_empty(&mut base.issue, &incoming.issue);
    fill_if_empty(&mut base.pages, &incoming.pages);
    if base.year.is_none() {
        base.year = incoming.year;
        base.date = incoming.date.clone();
    }
    if incoming.authors.len() > base.authors.len() {
        base.authors = incoming.authors.clone();
        base.creators = incoming.creators.clone();
    }
    base.rating = base.rating.max(incoming.rating);
    if incoming.status == "reading" {
        base.status = "reading".to_owned();
    }
    merge_collections(base, incoming);
}

/// 合并标签、目录、附件与去重批注集合。
fn merge_collections(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    for tag in &incoming.tags {
        if !base.tags.contains(tag) {
            base.tags.push(tag.clone());
        }
    }
    for fid in &incoming.folder_ids {
        if !base.folder_ids.contains(fid) {
            base.folder_ids.push(fid.clone());
        }
    }
    for att in &incoming.attachments {
        let dup = base.attachments.iter().any(|a| {
            a.id == att.id || (!att.fingerprint.is_empty() && a.fingerprint == att.fingerprint)
        });
        if !dup {
            base.attachments.push(att.clone());
        }
    }
    if !incoming.pdf_annotations.is_empty() {
        let mut combined = base.pdf_annotations.clone();
        combined.extend(incoming.pdf_annotations.iter().cloned());
        base.pdf_annotations = dedupe_annotations(combined);
    }
}

/// 目标字符串为空时采用候选值。
fn fill_if_empty(target: &mut String, candidate: &str) {
    if target.is_empty() && !candidate.is_empty() {
        *target = candidate.to_owned();
    }
}
