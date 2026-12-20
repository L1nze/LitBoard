//! 纯 Rust OOXML `.docx` 生成器：导出带 `ADDIN LitBoard.Citation.1` 可刷新复杂域与参考文献表的 Word 文档。

use litboard_integrations::{
    BibliographyFieldPayload, CitationFieldPayload, CitationItemPayload, CitationStyleKind,
    format_bibliography_field_code, format_citation_field_code, generate_bibliography_entries,
};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

const DOC_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#;

/// 生成包含可刷新 `ADDIN LitBoard.Citation.1` 复杂域与参考文献表的 OOXML `.docx` 字节。
pub fn export_refreshable_docx(
    ws: &WorkspaceSnapshot,
    style: CitationStyleKind,
) -> Result<Vec<u8>, String> {
    let active: Vec<&PaperSnapshot> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).collect();
    let doc_xml = build_document_xml(&active, ws, style)?;
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    write_zip_entry(&mut zip, "[Content_Types].xml", CONTENT_TYPES_XML.as_bytes(), opts)?;
    write_zip_entry(&mut zip, "_rels/.rels", ROOT_RELS_XML.as_bytes(), opts)?;
    write_zip_entry(&mut zip, "word/_rels/document.xml.rels", DOC_RELS_XML.as_bytes(), opts)?;
    write_zip_entry(&mut zip, "word/document.xml", doc_xml.as_bytes(), opts)?;
    zip.finish().map_err(|e| format!("封装 .docx ZIP 失败：{e}"))?;
    Ok(cursor.into_inner())
}

/// 将可刷新引文 `.docx` 写入目标路径并返回导出的文献条数。
pub fn write_refreshable_docx(
    path: &Path,
    ws: &WorkspaceSnapshot,
    style: CitationStyleKind,
) -> Result<usize, String> {
    let count = ws.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    let bytes = export_refreshable_docx(ws, style)?;
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, bytes).map_err(|e| format!("写入 .docx 文件失败：{e}"))?;
    Ok(count)
}

/// 向 ZIP 归档写入单个 UTF-8 XML 部件。
fn write_zip_entry(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    name: &str,
    data: &[u8],
    opts: SimpleFileOptions,
) -> Result<(), String> {
    zip.start_file(name, opts).map_err(|e| format!("创建 ZIP 项 {name} 失败：{e}"))?;
    zip.write_all(data).map_err(|e| format!("写入 ZIP 项 {name} 失败：{e}"))
}

/// 组装 `word/document.xml` 正文段落、可刷新引文复杂域与参考文献表域。
fn build_document_xml(
    active: &[&PaperSnapshot],
    ws: &WorkspaceSnapshot,
    style: CitationStyleKind,
) -> Result<String, String> {
    let mut body = String::new();
    body.push_str(&plain_paragraph("LitBoard 导出文献（含可刷新引文域）"));
    let mut cited_ids = Vec::with_capacity(active.len());
    for (idx, paper) in active.iter().enumerate() {
        cited_ids.push(paper.id.as_str().to_owned());
        let field_code = make_citation_code(paper)?;
        let display = render_display_citation(idx + 1, paper, style);
        body.push_str(&citation_paragraph(&paper.title, &field_code, &display));
    }
    let bib_entries = generate_bibliography_entries(&cited_ids, ws, style);
    body.push_str(&plain_paragraph("参考文献"));
    let bib_code = format_bibliography_field_code(&BibliographyFieldPayload {
        version: 1,
        entries: bib_entries.clone(),
    })
    .map_err(|e| e.to_string())?;
    let bib_display = if bib_entries.is_empty() { "（暂无参考文献）".into() } else { bib_entries.join("\n") };
    body.push_str(&complex_field_paragraph("", &bib_code, &bib_display));
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    ))
}

/// 生成单篇文献的 `ADDIN LitBoard.Citation.1` 域代码。
fn make_citation_code(paper: &PaperSnapshot) -> Result<String, String> {
    let payload = CitationFieldPayload {
        version: 1,
        zotero_citation_id: None,
        items: vec![CitationItemPayload {
            paper_id: paper.id.as_str().to_owned(),
            ..Default::default()
        }],
    };
    format_citation_field_code(&payload).map_err(|e| e.to_string())
}

/// 生成纯文本段落 XML。
fn plain_paragraph(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, xml_escape(text))
}

/// 生成含标题与可刷新引文复杂域的段落 XML。
fn citation_paragraph(title: &str, code: &str, display: &str) -> String {
    let prefix = format!("{title} ");
    complex_field_paragraph(&prefix, code, display)
}

/// 生成标准 Word OOXML 复杂域段落（begin → instrText → separate → display → end）。
fn complex_field_paragraph(prefix: &str, code: &str, display: &str) -> String {
    let lead = if prefix.is_empty() {
        String::new()
    } else {
        format!(r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#, xml_escape(prefix))
    };
    let display_runs: String = display
        .lines()
        .enumerate()
        .map(|(i, line)| {
            let br = if i > 0 { "<w:br/>" } else { "" };
            format!(r#"<w:r>{br}<w:t xml:space="preserve">{}</w:t></w:r>"#, xml_escape(line))
        })
        .collect();
    format!(
        r#"<w:p>{lead}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{display_runs}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        xml_escape(code)
    )
}

/// 渲染段落中默认显示的引文文本。
fn render_display_citation(index: usize, paper: &PaperSnapshot, style: CitationStyleKind) -> String {
    match style {
        CitationStyleKind::Numeric => format!("[{index}]"),
        CitationStyleKind::AuthorYear => {
            let author = paper.authors.first().map(String::as_str).unwrap_or("Anon");
            let year = paper.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
            format!("({author}, {year})")
        }
    }
}

/// 执行 XML 字符实体转义。
fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}
