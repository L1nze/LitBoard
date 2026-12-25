//! PDF/EPUB 本地文档检查与前五页元数据提取。

#[path = "pdf_import_authors.rs"]
mod authors;
#[path = "pdf_import_layout.rs"]
mod layout;
#[path = "pdf_import_publication.rs"]
mod publication;
#[path = "pdf_import_rules.rs"]
mod rules;
#[cfg(test)]
#[path = "pdf_import_metadata_tests.rs"]
mod tests;

use super::{derive_clean_title, extract_doi_from_text};
use authors::split_authors;
use rules::reference_heading;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::PdfTextSource;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use std::path::Path;

#[derive(Default)]
pub(super) struct InspectedDocument {
    pub(super) pages: Vec<String>,
    title: String,
    author: String,
    language: String,
    arxiv: String,
    link_doi: String,
    layout: Vec<Vec<layout::LayoutLine>>,
}

/// 打开文档，保留前五页版面与全部页面正文；无法打开时返回解析错误。
pub(super) fn inspect_document(ext: &str, bytes: &[u8]) -> Result<InspectedDocument, String> {
    match ext {
        "pdf" => inspect_pdf(bytes,true),
        "epub" => inspect_epub(bytes),
        _ => Err("不支持的文档格式".into()),
    }
}

/// 只打开一次 PDF，前五页保留题录分析所需的原始版面。
pub(super) fn inspect_pdf(bytes: &[u8], body: bool) -> Result<InspectedDocument, String> {
    let doc = PdfTextSource::open(bytes).map_err(|e| format!("解析 PDF 失败：{e}"))?;
    let meta = doc.metadata().unwrap_or_default();
    let count = doc.page_count();
    if count == 0 { return Err("解析 PDF 失败：文档没有页面".into()); }
    let (mut layout, limit) = (Vec::new(), if body { count } else { count.min(5) });
    let mut link_doi = extract_doi_from_text(&meta.subject).or_else(|| extract_doi_from_text(&meta.keywords)).unwrap_or_default();
    let mut arxiv = rules::extract_arxiv_id(&meta.subject).or_else(|| rules::extract_arxiv_id(&meta.keywords)).unwrap_or_default();
    let mut pages = Vec::with_capacity(limit.min(400));
    let mut in_refs = false;
    for idx in 0..limit {
        let (text, lines) = if body { doc.read(idx, idx < 5).unwrap_or_default() } else { (String::new(), doc.layout_only(idx).unwrap_or_default()) };
        if idx < 5 {
            let page_refs = lines.iter().any(|l| reference_heading(&l.text));
            if !in_refs {
                if arxiv.is_empty() { arxiv = raw_arxiv(&lines); }
                if !page_refs && (arxiv.is_empty() || link_doi.is_empty()) {
                    rules::scan_page_links(&doc.page_link_uris(idx), &mut link_doi, &mut arxiv);
                }
            }
            in_refs |= page_refs;
            layout.push(layout::visual_lines(&lines));
        }
        if body { pages.push(text); }
    }
    Ok(InspectedDocument { pages, layout, title: meta.title, author: meta.author, language: String::new(), arxiv, link_doi })
}

/// 在参考文献章节之前从原始视觉行提取 arXiv 编号。
fn raw_arxiv(lines: &[litboard_pdf_sys::RawTextLine]) -> String {
    lines.iter().take_while(|l| !reference_heading(&l.text))
        .find_map(|l| rules::extract_arxiv_id(&l.text)).unwrap_or_default()
}

/// 读取 EPUB 语义正文和原始书目。
fn inspect_epub(bytes: &[u8]) -> Result<InspectedDocument, String> {
    let doc = EpubDocument::open(bytes).map_err(|e| format!("解析 EPUB 失败：{e}"))?;
    let pages = doc.research_chapter_texts();
    if pages.is_empty() { return Err("解析 EPUB 失败：文档没有章节".into()); }
    Ok(InspectedDocument {
        pages, layout: Vec::new(), title: doc.title().trim().to_owned(), author: doc.creator().trim().to_owned(),
        language: doc.language().trim().to_owned(), arxiv: String::new(), link_doi: String::new(),
    })
}

impl InspectedDocument {
    /// PDF 优先保留版面标题及明确标注的出版信息，文档属性用于补缺。
    pub(super) fn fill_new_paper(&self, paper: &mut PaperSnapshot, path: &Path, ext: &str) {
        let first = if ext == "epub" { self.pages.first().map(String::as_str).unwrap_or("") } else { "" };
        let clean_meta = if ext == "pdf" { rules::clean_title(&self.title) } else { self.title.clone() };
        let meta_title = if ext == "pdf" && !rules::usable_lookup_title(&clean_meta) { "" } else { clean_meta.as_str() };
        paper.title = derive_clean_title(meta_title, first, path);
        paper.authors = split_authors(&self.author);
        paper.language.clone_from(&self.language);
        if ext != "pdf" { return; }
        let lines = self.layout_lines();
        let candidate = layout::guess_title(&self.layout);
        if let Some(title) = explicit_title(&lines).or_else(|| candidate.as_ref().map(|c| c.text.clone())) { paper.title = title; }
        let labeled_authors = block_value(&lines, &["作者", "authors", "author"], 400).map(|value| split_authors(&value)).unwrap_or_default();
        let visual_authors = candidate.as_ref().map(|c| layout::authors_from_layout(&self.layout, c)).unwrap_or_default();
        if !labeled_authors.is_empty() { paper.authors = labeled_authors; }
        else if !visual_authors.is_empty() { paper.authors = visual_authors; }
        paper.abstract_text = block_value(&lines, &["abstract", "summary", "摘要"], 5000).unwrap_or_default();
        publication::fill_publication(paper, &self.layout, &lines);
    }

    /// 自动查询仅使用明确标题标签、可靠标题版面或可信文档属性。
    pub(super) fn lookup_title(&self) -> Option<String> {
        labeled_value(&self.layout_lines(), &["题目", "标题", "题名", "title"])
            .map(|title| rules::clean_title(&title)).filter(|title| rules::usable_lookup_title(title))
            .or_else(|| layout::guess_title(&self.layout).filter(|c| c.reliable && rules::usable_lookup_title(&c.text)).map(|c| c.text))
            .or_else(|| { let title = rules::clean_title(&self.title); rules::usable_lookup_title(&title).then_some(title) })
    }

    /// 将各页视觉文本行拆分为独立元数据字段行。
    fn layout_lines(&self) -> Vec<Vec<&str>> {
        self.layout.iter().map(|page| page.iter().flat_map(|line| metadata_segments(&line.text)).collect()).collect()
    }

    /// 前五页优先显式 DOI 及超链接 DOI，参考文献章节的 DOI 不参与身份匹配。
    pub(super) fn doi(&self, ext: &str) -> String {
        let pages = if ext == "pdf" { self.layout_lines() } else {
            self.pages.iter().take(5).map(|page| page.lines().collect()).collect()
        };
        doi_from_front(&pages)
            .or_else(|| (!self.link_doi.is_empty()).then(|| self.link_doi.clone()))
            .unwrap_or_default()
    }

    /// 前五页提取标准 arXiv 编号（排除参考文献区与非 PDF 文档）。
    pub(super) fn arxiv_id(&self, ext: &str) -> String {
        if ext != "pdf" { return String::new(); }
        if !self.arxiv.is_empty() { return self.arxiv.clone(); }
        let from_body: Vec<Vec<&str>> = self.pages.iter().take(5).map(|p| p.lines().collect()).collect();
        rules::arxiv_from_front(&self.layout_lines()).or_else(|| rules::arxiv_from_front(&from_body)).unwrap_or_default()
    }
}

/// 提取明确标题标签对应的有效文献题名。
fn explicit_title(lines: &[Vec<&str>]) -> Option<String> {
    block_value(lines, &["题目", "标题", "题名", "title"], 350).map(|title| rules::clean_title(&title))
        .filter(|title| (4..=350).contains(&title.chars().count()) && !rules::front_matter(title))
}

/// 从文档前部提取DOI，遇参考文献章节停止。
fn doi_from_front(pages: &[Vec<&str>]) -> Option<String> {
    let mut fallback = None;
    for page in pages {
        for (idx, line) in page.iter().enumerate() {
            if rules::reference_heading(line) { return fallback; }
            if let Some(value) = label_value(line, &["doi"]) {
                let value = if value.is_empty() { page.get(idx + 1).copied().unwrap_or("") } else { value };
                if let Some(doi) = extract_doi_from_text(value) { return Some(doi); }
            }
            if let Some(doi) = rules::extract_inline_doi(line) { return Some(doi); }
            if fallback.is_none() && rules::doi_identifier_line(line) { fallback = extract_doi_from_text(line); }
        }
    }
    fallback
}

/// 中文汉字间的分散空白来自文本层，英文单词和中英混排间的空白保留。
fn clean_cjk_whitespace(value: &str) -> String {
    let mut result = String::new();
    let mut previous = None;
    let mut pending_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() { pending_space = true; continue; }
        if pending_space && previous.is_some_and(|prev| !(layout::is_cjk(prev) && layout::is_cjk(ch))) {
            result.push(' ');
        }
        result.push(ch);
        previous = Some(ch);
        pending_space = false;
    }
    result
}

/// 匹配行首完整标签或单独的摘要/关键词标题，避免误取“通信作者：”。
fn label_value<'a>(line: &'a str, labels: &[&str]) -> Option<&'a str> {
    if let Some((label, value)) = line.split_once([':', '：']) {
        let label = label.split_whitespace().collect::<String>().to_ascii_lowercase();
        if labels.contains(&label.as_str()) { return Some(value.trim()); }
    }
    let lower = line.split_whitespace().collect::<String>().to_ascii_lowercase();
    if labels.contains(&lower.as_str()) { return Some(""); }
    for prefix in ["abstract", "summary", "keywords", "key words"] {
        if !labels.contains(&prefix.replace(' ', "").as_str()) { continue; }
        if line.get(..prefix.len()).is_some_and(|l| l.eq_ignore_ascii_case(prefix)) {
            let tail = line[prefix.len()..].trim_start();
            if tail.starts_with(['—', '–', '-']) { return Some(tail.trim_start_matches(['—', '–', '-']).trim()); }
        }
    }
    None
}

const LABELS: &[&str] = &[
    "title", "题目", "标题", "题名", "abstract", "summary", "摘要", "authors", "author", "作者", "keywords", "关键词",
    "journal", "venue", "conference", "期刊", "杂志", "会议", "year", "年份", "date", "doi", "引用格式", "citation",
    "publicationdate", "出版日期", "网络首发日期", "网络首发时间", "volume", "issue", "pages", "issn", "vol.", "no.", "pp.",
    "卷", "期", "页码", "作者简介", "通信作者", "通讯作者", "correspondingauthor", "基金项目", "收稿日期", "修回日期",
    "机构", "单位", "中图分类号", "文献标志码", "文献标识码", "文章编号",
];

/// 识别题录标签、文章编号及卷期说明行。
pub(super) fn is_metadata_line(line: &str) -> bool {
    let compact = line.split_whitespace().collect::<String>().to_ascii_lowercase();
    label_value(line, LABELS).is_some() || compact.starts_with("文章编号")
        || (compact.contains("vol.") && compact.contains("no.")) || publication::publication_footer(line)
}

/// 同一视觉行可能包含首发页的多项字段，拆分明确标签避免吞掉后续值。
fn metadata_segments(mut line: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    while let Some(colon) = line.find([':', '：']) {
        let label = line[..colon].split_whitespace().collect::<String>().to_ascii_lowercase();
        if !LABELS.contains(&label.as_str()) { break; }
        let start = colon + line[colon..].chars().next().expect("colon").len_utf8();
        let (part, ends) = split_inline_boundary(&line[start..]);
        if !ends { break; }
        let end = start + part.len();
        segments.push(line[..end].trim_end());
        line = line[end..].trim_start();
    }
    segments.push(line);
    segments
}

/// 标签块允许续行，但遇其他标签或章节边界立即结束。
fn block_value(pages: &[Vec<&str>], labels: &[&str], limit: usize) -> Option<String> {
    for page in pages {
        for (idx, line) in page.iter().enumerate() {
            let Some(first) = label_value(line, labels) else { continue; };
            let mut value = String::new();
            for line in std::iter::once(first).chain(page.iter().skip(idx + 1).copied()) {
                if is_metadata_line(line) || heading_boundary(line) { break; }
                let (part, ends) = split_inline_boundary(line);
                if labels.contains(&"作者") && layout::author_band_noise(part) && !part.is_empty() { break; }
                if !value.is_empty() { value.push(' '); }
                value.push_str(part.trim());
                if ends || value.chars().count() >= limit { break; }
            }
            let value = clean_cjk_whitespace(&value);
            if !value.is_empty() { return Some(value.chars().take(limit).collect()); }
        }
    }
    None
}

/// 一行内可能合并多个标签，尝试在下一个清晰标签处截断。
fn split_inline_boundary(line: &str) -> (&str, bool) {
    let lower = line.to_ascii_lowercase();
    let boundary = LABELS.iter().copied().chain(["key words", "corresponding author"]).filter_map(|label| {
        [":", "：", " :", " ："].into_iter().filter_map(|colon| lower.find(&format!("{label}{colon}"))).min()
    }).min();
    if let Some(offset) = boundary { (&line[..offset], true) } else { (line, false) }
}

/// 识别引言等章节边界，终止元数据续行提取。
fn heading_boundary(line: &str) -> bool {
    let lower = line.split_whitespace().collect::<String>().to_ascii_lowercase();
    let heading = lower.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '、'));
    heading.starts_with("引言") || heading == "introduction" || heading.starts_with("introduction:") || heading.starts_with("研究背景")
}

/// 显式字段只取标签值；标签独立成行时可从下一行取值。
fn labeled_value(pages: &[Vec<&str>], labels: &[&str]) -> Option<String> {
    pages.iter().find_map(|page| page.iter().enumerate().find_map(|(i, line)| {
        let value = label_value(line, labels)?;
        let value = if value.is_empty() { page.get(i + 1).copied().filter(|next| !is_metadata_line(next))? } else { value };
        let value = split_inline_boundary(value).0.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }))
}
