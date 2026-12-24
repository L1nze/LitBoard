//! 阅读笔记 Word 导出，按正文顺序收集定位、引文和本地图片。
#![forbid(unsafe_code)]

#[path = "reader_docx_blocks.rs"]
mod blocks;
#[path = "reader_docx_image.rs"]
mod image;
#[path = "reader_docx_text.rs"]
mod text;

use crate::excerpt_sync::{ParsedExcerpt, parse_excerpts};
use crate::live_docx::{format::{self, Citation}, package};
use litboard_citation::{CslStyle, render_csl_document};
use litboard_integrations::CitationItemPayload;
use litboard_model::{AnnotationSnapshot, NoteSnapshot, PaperSnapshot};
use std::collections::HashMap;
use std::path::Path;

struct NoteDocx<'a> {
    body: Vec<Piece<'a>>,
    papers: HashMap<&'a str, &'a PaperSnapshot>,
    images: image::Images<'a>,
}

enum Piece<'a> {
    Xml(String),
    Citation(Citation<'a>),
}

/// 构造阅读笔记及批注的可刷新文档。
pub(super) fn build(paper: &PaperSnapshot, notes: &[&NoteSnapshot], papers: &[&PaperSnapshot], style: &CslStyle, config: Option<&Path>) -> Result<Vec<u8>, String> {
    let index = papers.iter().copied().filter(|paper| paper.deleted_at.is_none())
        .map(|paper| (paper.id.as_str(), paper)).collect();
    let mut doc = NoteDocx { body: Vec::new(), papers: index, images: image::Images::new(config) };
    if !notes.iter().any(|n| n.paper_id.is_empty()) {
        doc.xml(format::heading(&paper.title, 32));
        doc.xml(format::paragraph(&super::format_citation_header(paper)));
    }
    if !notes.is_empty() || !paper.notes.trim().is_empty() { doc.xml(format::heading("阅读笔记", 26)); }
    if !paper.notes.trim().is_empty() && !notes.iter().any(|note| note.content == paper.notes) {
        doc.markdown(&paper.notes);
    }
    for note in notes {
        doc.xml(format::heading(&note.title, 24));
        doc.markdown(&crate::rich_note::markdown(note, papers));
    }
    let mut annotations: Vec<_> = crate::reader_services::resolved_annotations(paper).collect();
    if !annotations.is_empty() { doc.xml(format::heading("批注摘录", 26)); }
    annotations.sort_by_key(|a| (a.position.page_index.unwrap_or(0), a.created_at));
    for ann in annotations { doc.annotation(paper, ann); }
    doc.finish(style)
}

impl NoteDocx<'_> {
    /// 将已生成的 XML 放入正文队列。
    fn xml(&mut self, xml: String) { self.body.push(Piece::Xml(xml)); }

    /// 输出排序后的批注、页码、评论及引文。
    fn annotation(&mut self, paper: &PaperSnapshot, ann: &AnnotationSnapshot) {
        let locator = page_locator(ann.position.page_index);
        let page = if locator.is_empty() { "EPUB".into() } else { format!("P.{locator}") };
        self.xml(format::paragraph(&format!("「{}」 ({page} · {})", ann.text.trim(), ann.kind)));
        if !ann.comment.trim().is_empty() {
            self.xml(format::paragraph(&format!("批注：{}", ann.comment.trim())));
        }
        let item = CitationItemPayload { paper_id: paper.id.as_str().into(), locator, ..Default::default() };
        self.citation_paragraph(item, &paper.title);
    }

    /// 按原顺序展开正文和摘录，消费内部锚点。
    fn markdown(&mut self, markdown: &str) {
        let mut cursor = 0;
        for excerpt in parse_excerpts(markdown) {
            self.markdown_text(&markdown[cursor..excerpt.start]);
            cursor = excerpt.end;
            self.excerpt(excerpt);
        }
        self.markdown_text(&markdown[cursor..]);
    }

    /// 保留摘录内容、评论及一基页码。
    fn excerpt(&mut self, excerpt: ParsedExcerpt) {
        if !excerpt.quote.is_empty() { self.xml(format::paragraph(&excerpt.quote)); }
        if !excerpt.comment.is_empty() { self.xml(format::paragraph(&excerpt.comment)); }
        let item = CitationItemPayload {
            paper_id: excerpt.meta.paper_id,
            locator: page_locator(excerpt.meta.page_index),
            ..Default::default()
        };
        self.citation_paragraph(item, &excerpt.meta.paper_title);
    }

    /// 将正文与表格按原顺序写入段落计划。
    fn markdown_text(&mut self, markdown: &str) {
        let mut lines = markdown.lines().peekable();
        let mut code = false;
        while let Some(raw) = lines.next() {
            let line = raw.trim();
            if line.starts_with("```") { code = !code; continue; }
            if code { self.xml(format::paragraph(raw)); continue; }
            if line.is_empty() || self.table(&mut lines, line) { continue; }
            if let Some(heading) = text::heading(line) {
                self.xml(format::heading(heading, 24));
            } else {
                self.inline_paragraph(line);
            }
        }
    }

    /// 把普通文字、图片与引用排入同一段落。
    fn inline_paragraph(&mut self, line: &str) {
        self.xml("<w:p>".into());
        for part in text::inline_parts(text::strip_list_marker(line)) {
            match part {
                text::Part::Text(value) => self.styled_text(&value),
                text::Part::Image(label, path) => {
                    let xml = match self.images.drawing(&path) {
                        Ok(run) => run,
                        Err(reason) => format::text_run(&format!("[图片：{label} · {reason}]")),
                    };
                    self.xml(xml);
                }
                text::Part::Citation(item, label) => self.citation(item, &label),
            }
        }
        self.xml("</w:p>".into());
    }

    /// 独立输出摘录或批注的引文段落。
    fn citation_paragraph(&mut self, item: CitationItemPayload, fallback: &str) {
        self.xml("<w:p>".into());
        self.citation(item, fallback);
        self.xml("</w:p>".into());
    }

    /// 保留有效引用，缺失题录沿用链接显示文字。
    fn citation(&mut self, item: CitationItemPayload, fallback: &str) {
        if let Some(&paper) = self.papers.get(item.paper_id.as_str()) {
            self.body.push(Piece::Citation(Citation { paper, item }));
        } else if fallback.is_empty() {
            self.xml(format::text_run("（来源文献不在库中）"));
        } else {
            self.xml(format::text_run(fallback));
        }
    }

    /// 统一渲染引文与书目，再与媒体一起封包。
    fn finish(self, style: &CslStyle) -> Result<Vec<u8>, String> {
        let clusters: Vec<_> = self.body.iter().filter_map(|piece| match piece {
            Piece::Citation(citation) => Some(vec![citation.cite()]),
            Piece::Xml(_) => None,
        }).collect();
        let rendered = render_csl_document(style, &clusters)?;
        let mut citations = rendered.citations.iter();
        let mut body = String::new();
        for piece in self.body {
            match piece {
                Piece::Xml(xml) => body.push_str(&xml),
                Piece::Citation(citation) => {
                    let display = citations.next().ok_or("缺少笔记引文显示结果")?;
                    body.push_str(&citation.field(display)?);
                }
            }
        }
        body.push_str(&format::bibliography(style, &rendered.bibliography)?);
        let parts = self.images.parts().iter().map(|media| (media.name.as_str(), media.bytes.as_slice()));
        package(&body, Some(&self.images.relationships()), parts)
    }
}

/// 将合法零基页码转换为引文定位。
fn page_locator(page: Option<i64>) -> String {
    page.filter(|&page| page >= 0).and_then(|page| page.checked_add(1)).map(|page| page.to_string()).unwrap_or_default()
}
