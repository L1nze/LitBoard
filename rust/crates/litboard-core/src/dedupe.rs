//! 自动导入查重（PDF 指纹 → DOI）及用户确认的重复条目合并。

use crate::attachment_merge::merge_attachments;
pub use crate::attachment_merge::{PaperMergeAliases, SourceAliases};
use litboard_model::{
    PaperSnapshot, authors_from_creators, normalize_doi, normalize_hex64, parse_creator_name,
};
use std::collections::{HashMap, HashSet};

/// 一次建成的自动导入查重索引（所有 PDF 指纹 → DOI）。
#[derive(Debug, Default)]
pub struct DedupeIndex {
    by_fingerprint: HashMap<String, usize>,
    by_doi: HashMap<String, usize>,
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

    /// 增量登记单条活跃文献的指纹与 DOI（免全库重建）。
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
    }

    /// 按「PDF 指纹 → DOI」查找已有重复条目下标。
    pub fn find_match(&self, candidate: &PaperSnapshot) -> Option<usize> {
        for fp in paper_pdf_fingerprints(candidate) {
            if let Some(&pos) = self.by_fingerprint.get(&fp) {
                return Some(pos);
            }
        }
        let doi = normalize_doi(&candidate.doi).to_ascii_lowercase();
        if !doi.is_empty()
            && let Some(&pos) = self.by_doi.get(&doi)
        {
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

/// 规范化标题用于手动查重提示（忽略大小写与标点空白）。
pub fn normalize_title_key(title: &str) -> String {
    let key: String = title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if key.chars().count() < 6 {
        String::new()
    } else {
        key
    }
}

/// 评估条目元数据完整度分数，合并时优先保留信息最全者。
pub fn completeness_score(p: &PaperSnapshot) -> usize {
    let texts = [
        &p.doi,
        &p.abstract_text,
        &p.venue,
        &p.url,
        &p.oa_url,
        &p.openalex_id,
        &p.pdf_path,
        &p.pdf_fingerprint,
        &p.key,
        &p.volume,
        &p.pages,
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

/// 合并文献并保留既有领域入口。
pub fn merge_into_base(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    merge_into_base_with_aliases(base, incoming);
}

/// 用户确认合并，同时返回两方定位映射。
pub fn merge_into_base_with_aliases(base: &mut PaperSnapshot, incoming: &PaperSnapshot) -> PaperMergeAliases {
    if incoming.citations > base.citations {
        base.citations = incoming.citations;
        base.citation_source = incoming.citation_source.clone();
        base.citation_updated_at = incoming.citation_updated_at.clone();
    }
    merge_missing_metadata(base, incoming);
    if incoming.authors.len() > base.authors.len() {
        base.authors = incoming.authors.clone();
        base.creators.retain(|c| c.creator_type != "author");
        base.creators.extend(incoming.creators.iter().filter(|c| c.creator_type == "author").cloned());
    }
    merge_creators(base, incoming);
    base.key_pinned |= incoming.key_pinned;
    if incoming.added_at > 0 && (base.added_at == 0 || incoming.added_at < base.added_at) {
        base.added_at = incoming.added_at;
    }
    base.rating = base.rating.max(incoming.rating);
    if incoming.status == "reading" {
        base.status = "reading".to_owned();
    }
    merge_collections(base, incoming)
}

/// 自动导入只补空元数据，合并附件、批注、标签和目录。
pub fn merge_import_into_base(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    merge_missing_metadata(base, incoming);
    merge_creators(base, incoming);
    merge_collections(base, incoming);
}

/// 规范化新导入条目自身的附件和批注归属。
pub fn dedupe_import_attachments(paper: &mut PaperSnapshot) {
    merge_attachments(paper, None);
}

/// 只用来源文献补齐缺失字段。
fn merge_missing_metadata(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    merge_bibliographic_fields(base, incoming);
    if base.citations.is_none() {
        base.citations = incoming.citations;
    }
    for (name, value) in &incoming.bibtex_extra {
        fill_if_empty(base.bibtex_extra.entry(name.clone()).or_default(), value);
    }
    if base.year.is_none() {
        base.year = incoming.year;
    }
    if base.year == incoming.year {
        fill_if_empty(&mut base.date, &incoming.date);
    }
}

/// 补齐文献缺失的出版信息及检索标识。
fn merge_bibliographic_fields(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    fill_if_empty(&mut base.doi, &incoming.doi);
    fill_if_empty(&mut base.venue, &incoming.venue);
    fill_if_empty(&mut base.abstract_text, &incoming.abstract_text);
    fill_if_empty(&mut base.url, &incoming.url);
    fill_if_empty(&mut base.volume, &incoming.volume);
    fill_if_empty(&mut base.issue, &incoming.issue);
    fill_if_empty(&mut base.pages, &incoming.pages);
    fill_if_empty(&mut base.publisher, &incoming.publisher);
    fill_if_empty(&mut base.place, &incoming.place);
    fill_if_empty(&mut base.series, &incoming.series);
    fill_if_empty(&mut base.issn, &incoming.issn);
    fill_if_empty(&mut base.isbn, &incoming.isbn);
    fill_if_empty(&mut base.edition, &incoming.edition);
    fill_if_empty(&mut base.language, &incoming.language);
    fill_if_empty(&mut base.access_date, &incoming.access_date);
    fill_if_empty(&mut base.oa_url, &incoming.oa_url);
    fill_if_empty(&mut base.openalex_id, &incoming.openalex_id);
    fill_if_empty(&mut base.key, &incoming.key);
}

/// 作者及编辑者仅在对应角色为空时补充，保留用户已有姓名。
fn merge_creators(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    merge_authors(base, incoming);
    if !base.creators.iter().any(|c| c.creator_type == "editor") {
        base.creators.extend(
            incoming
                .creators
                .iter()
                .filter(|c| c.creator_type == "editor")
                .cloned(),
        );
    }
    if base.authors.is_empty() {
        base.authors = authors_from_creators(&base.creators);
    }
}

/// 补充缺失作者并从已有姓名恢复结构化创作者。
fn merge_authors(base: &mut PaperSnapshot, incoming: &PaperSnapshot) {
    if !base.creators.iter().any(|c| c.creator_type == "author") {
        if base.authors.is_empty() {
            base.authors = incoming.authors.clone();
            base.creators.extend(
                incoming
                    .creators
                    .iter()
                    .filter(|c| c.creator_type == "author")
                    .cloned(),
            );
        }
        if !base.creators.iter().any(|c| c.creator_type == "author") {
            base.creators.extend(
                base.authors
                    .iter()
                    .filter_map(|name| parse_creator_name(name)),
            );
        }
    }
}

/// 合并标签、目录、附件与去重批注集合。
fn merge_collections(base: &mut PaperSnapshot, incoming: &PaperSnapshot) -> PaperMergeAliases {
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
    merge_attachments(base, Some(incoming))
}

/// 目标字符串为空时采用候选值。
fn fill_if_empty(target: &mut String, candidate: &str) {
    if target.is_empty() && !candidate.is_empty() {
        *target = candidate.to_owned();
    }
}
