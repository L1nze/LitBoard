//! 离线生成带可刷新 Word 引文和参考文献的 DOCX。

#[path = "reader_docx_format.rs"]
pub(crate) mod format;

use crate::state::AppState;
use format::Citation;
use litboard_citation::{CslStyle, preset_csl_style, render_csl_document};
use litboard_integrations::{CitationItemPayload, CitationStyleKind};
use litboard_model::WorkspaceSnapshot;
use std::io::{Cursor, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpeg" ContentType="image/jpeg"/>
  <Default Extension="gif" ContentType="image/gif"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

const DOC_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#;

impl AppState {
    /// 离线解析 Word 面板当前选定的样式。
    pub(crate) fn export_csl_style(&self) -> Result<CslStyle, String> {
        let word = &self.integrations.word;
        let key = word.current_style_key();
        word.csl_source.load(&key).map(|choice| choice.style)
            .map_err(|error| format!("载入 CSL 失败：{error}"))
    }
}

/// 兼容按数字制或作者年份制导出 Word 的接口。
pub fn export_refreshable_docx(ws: &WorkspaceSnapshot, style: CitationStyleKind) -> Result<Vec<u8>, String> {
    export_with_style(ws, &legacy_style(style))
}

/// 兼容按数字制或作者年份制写入 Word 的接口。
pub fn write_refreshable_docx(path: &Path, ws: &WorkspaceSnapshot, style: CitationStyleKind) -> Result<usize, String> {
    write_styled_docx(path, ws, &legacy_style(style))
}

/// 解析旧公开接口的两种排版选项。
fn legacy_style(style: CitationStyleKind) -> CslStyle {
    preset_csl_style(match style { CitationStyleKind::Numeric => "ieee", CitationStyleKind::AuthorYear => "apa" })
}

/// 用选定的 CSL 样式渲染并原子写入 Word。
pub(crate) fn write_styled_docx(path: &Path, ws: &WorkspaceSnapshot, style: &CslStyle) -> Result<usize, String> {
    let count = ws.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    if count == 0 { return Err("文献库为空".into()); }
    write_docx(path, &export_with_style(ws, style)?)?;
    Ok(count)
}

/// 生成所有正文域及按 CSL 排序的参考文献。
fn export_with_style(ws: &WorkspaceSnapshot, style: &CslStyle) -> Result<Vec<u8>, String> {
    let citations: Vec<_> = ws.papers.iter().filter(|paper| paper.deleted_at.is_none()).map(|paper| {
        Citation { paper, item: CitationItemPayload { paper_id: paper.id.as_str().into(), ..Default::default() } }
    }).collect();
    let clusters: Vec<_> = citations.iter().map(|citation| vec![citation.cite()]).collect();
    let rendered = render_csl_document(style, &clusters)?;
    let mut body = format::paragraph("LitBoard 导出文献（含可刷新引文域）");
    for (citation, display) in citations.iter().zip(&rendered.citations) {
        body.push_str("<w:p>");
        body.push_str(&format::text_run(&format!("{} ", citation.paper.title)));
        body.push_str(&citation.field(display)?);
        body.push_str("</w:p>");
    }
    body.push_str(&format::bibliography(style, &rendered.bibliography)?);
    package(&body, None, [])
}

/// 原子写入完整文件，失败时保留目标。
pub(crate) fn write_docx(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::cred_vault::atomic_write_bytes(path, bytes).map_err(|e| format!("写入 .docx 文件失败：{e}"))
}

/// 封装正文、关系及可选媒体部件。
pub(crate) fn package<'a>(body: &str, rels: Option<&str>, media: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result<Vec<u8>, String> {
    let document = format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body}<w:sectPr/></w:body></w:document>"#);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("[Content_Types].xml", CONTENT_TYPES_XML.as_bytes()),
        ("_rels/.rels", ROOT_RELS_XML.as_bytes()),
        ("word/_rels/document.xml.rels", rels.unwrap_or(DOC_RELS_XML).as_bytes()),
        ("word/document.xml", document.as_bytes()),
    ] {
        write_part(&mut zip, name, bytes)?;
    }
    for (name, bytes) in media { write_part(&mut zip, name, bytes)?; }
    zip.finish().map(Cursor::into_inner).map_err(|e| format!("封装 .docx 失败：{e}"))
}

/// 压缩写入一个 DOCX 部件。
fn write_part(zip: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, bytes: &[u8]) -> Result<(), String> {
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(name, opts).map_err(|e| format!("创建 ZIP 项 {name} 失败：{e}"))?;
    zip.write_all(bytes).map_err(|e| format!("写入 ZIP 项 {name} 失败：{e}"))
}
