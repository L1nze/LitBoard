//! 正式库正文来源解析，仅使用已登记附件和匹配的 OCR 正文。

use crate::error::AgentError;
use litboard_protocol::PaperSnapshot;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::{PdfTextSource, sha256_hex};
use litboard_search::{FulltextRecord, SharedFulltextStore};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, Prefix};

const MAX_DOCUMENT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Pdf, Epub, Cached }

pub(super) struct Attachment<'a> {
    pub(super) id: String,
    path: &'a str,
    kind: Kind,
    primary: bool,
}

/// 显式附件必须属于活跃文献；自动选择主 PDF，其次 EPUB。
pub(super) fn choose_attachment<'a>(paper: &'a PaperSnapshot, explicit: Option<&str>, allow_index: bool) -> Result<Attachment<'a>, AgentError> {
    let classify = |kind: &str, path: &str| {
        let ext = Path::new(path).extension().and_then(|s| s.to_str()).unwrap_or("");
        if kind.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("pdf") { Some(Kind::Pdf) }
        else if kind.eq_ignore_ascii_case("epub") || ext.eq_ignore_ascii_case("epub") { Some(Kind::Epub) }
        else { None }
    };
    let primary = paper.attachments.iter().find(|a| classify(&a.kind, &a.path) == Some(Kind::Pdf))
        .or_else(|| paper.attachments.iter().find(|a| classify(&a.kind, &a.path) == Some(Kind::Epub)));
    if let Some(id) = explicit.filter(|s| !s.is_empty()) {
        if primary.is_none() && id == format!("att_{}", paper.id.as_str()) {
            return Ok(Attachment { id: id.into(), path: &paper.pdf_path, kind: Kind::Pdf, primary: true });
        }
        let a = paper.attachments.iter().find(|a| a.id.as_str() == id)
            .ok_or_else(|| AgentError::NotFound("指定附件不属于该文献".into()))?;
        let kind = classify(&a.kind, &a.path).or_else(|| allow_index.then_some(Kind::Cached))
            .ok_or_else(|| AgentError::InvalidInput("精读仅支持 PDF / EPUB 正文".into()))?;
        return Ok(Attachment { id: id.into(), path: &a.path, kind, primary: primary.is_some_and(|p| p.id == a.id) });
    }
    if let Some(a) = primary {
        return Ok(Attachment { id: a.id.as_str().into(), path: &a.path, kind: classify(&a.kind, &a.path).expect("已筛选 PDF/EPUB"), primary: true });
    }
    if allow_index && paper.pdf_path.trim().is_empty() && let Some(a) = paper.attachments.first() {
        return Ok(Attachment { id: a.id.as_str().into(), path: &a.path, kind: Kind::Cached, primary: false });
    }
    Ok(Attachment { id: format!("att_{}", paper.id.as_str()), path: &paper.pdf_path, kind: Kind::Pdf, primary: true })
}

enum Document {
    Pdf(PdfTextSource<'static>),
    Epub(Box<EpubDocument>),
}

impl Document {
    /// 页数沿用阅读器真实章节或页码。
    fn page_count(&self) -> usize {
        match self {Self::Pdf(doc)=>doc.page_count(),Self::Epub(doc)=>doc.page_count()}
    }

    /// 不经过渲染与文字选区计算。
    fn page_text(&self, page: usize) -> Option<String> {
        match self {
            Self::Pdf(doc)=>doc.page_text(page).ok(),
            Self::Epub(doc)=>doc.research_page_text(page).ok(),
        }
    }
}

pub(super) struct PageSource {
    doc: Option<Document>,
    /// 只给纯原生 PDF 使用位置缓存。
    pub(super) digest: Option<String>,
    cached: Option<FulltextRecord>,
    pub(super) method: String,
    pub(super) verified: bool,
}

pub(super) struct PageText {
    pub(super) text: String,
    pub(super) method: String,
    pub(super) missing: bool,
}

impl PageSource {
    /// 返回实际文档或已存索引的页数。
    pub(super) fn count(&self) -> usize {
        self.doc.as_ref().map_or_else(|| self.cached.as_ref().map_or(0, |c| c.pages.len()), |d| d.page_count())
    }

    /// 读取指定页正文，必要时使用匹配的识别缓存。
    pub(super) fn page(&self, page: usize) -> PageText {
        let native = self.doc.as_ref().and_then(|d| d.page_text(page));
        let cached = self.cached.as_ref().and_then(|c| c.pages.get(page)).filter(|t| !t.trim().is_empty());
        if let Some(text) = cached && native.as_ref().is_none_or(|n| n.trim().chars().count() <= 20 && text.chars().count() > n.chars().count()) {
            let method = self.cached.as_ref().map_or(self.method.as_str(), |c| c.method.as_str());
            return PageText { text: text.clone(), method: method.into(), missing: false };
        }
        let text = native.unwrap_or_default();
        PageText { missing: text.trim().is_empty(), text, method: self.method.clone() }
    }
}

/// 使用真实文件。已存 OCR 仅在同附件指纹和页数均匹配时补足扫描页。
pub(super) fn open_source(paper: &PaperSnapshot, att: &Attachment<'_>, store: Option<&SharedFulltextStore>, allow_index: bool) -> Result<PageSource, String> {
    let cached = read_index(paper, att, store, false);
    match read_document(att, cached.as_ref()) {
        Ok(source) => Ok(source),
        Err(err) if allow_index => {
            let Some(record) = cached.or_else(|| read_index(paper, att, store, true)).filter(|r| !r.pages.is_empty()) else { return Err(err) };
            Ok(PageSource { doc: None, digest: None, method: record.method.clone(), cached: Some(record), verified: false })
        }
        Err(err) => Err(err),
    }
}

/// 按附件身份读取索引正文，按需限定识别来源。
fn read_index(paper: &PaperSnapshot, att: &Attachment<'_>, store: Option<&SharedFulltextStore>, allow_index: bool) -> Option<FulltextRecord> {
    let store = store?;
    store.with_store(|s| {
        if !allow_index {
            let meta = s.entry_meta(paper.id.as_str(), &att.id).ok().flatten().or_else(|| {
                if att.primary { s.entry_meta(paper.id.as_str(), "").ok().flatten() } else { None }
            });
            if !meta.is_some_and(|m| m.method == "ocr") { return None; }
        }
        s.get(paper.id.as_str(), &att.id, att.primary).ok().flatten()
    })
}

/// 解析登记附件并校验识别缓存指纹及页数。
fn read_document(att: &Attachment<'_>, cached: Option<&FulltextRecord>) -> Result<PageSource, String> {
    if att.kind == Kind::Cached { return Err("该附件仅支持已存索引正文".into()); }
    let bytes = read_local_file(att.path)?;
    let mut digest=None;
    let (doc, method, ocr) = match att.kind {
        Kind::Pdf => {
            let key=sha256_hex(&bytes);
            let ocr = cached.filter(|r| r.method == "ocr" && r.fingerprint == key);
            let pdf = PdfTextSource::from_bytes(bytes).map_err(|_| "无法解析登记的 PDF".to_owned())?;
            let ocr = ocr.filter(|r|r.pages.len()==pdf.page_count()).cloned();
            if ocr.is_none() {digest=Some(key);}
            (Document::Pdf(pdf), "pdf", ocr)
        }
        Kind::Epub => (Document::Epub(Box::new(EpubDocument::open(&bytes).map_err(|_| "无法解析登记的 EPUB".to_owned())?)), "epub", None),
        Kind::Cached => unreachable!("已在读取本地文件前处理"),
    };
    if doc.page_count() == 0 { return Err("附件没有可读取页面或章节".into()); }
    Ok(PageSource { doc: Some(doc), digest, cached: ocr, method: method.into(), verified: true })
}

/// 校验本地附件绝对路径及大小后读取字节。
fn read_local_file(raw: &str) -> Result<Vec<u8>, String> {
    let path = Path::new(raw);
    let network = matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) | Prefix::DeviceNS(_)));
    if !path.is_absolute() || network { return Err("附件没有登记可读取的本地绝对路径".into()); }
    let meta = path.metadata().map_err(|_| "本地附件不可读取".to_owned())?;
    if !meta.is_file() || meta.len() > MAX_DOCUMENT_BYTES { return Err("附件不是受支持的本地文件或超过读取大小上限".into()); }
    let file = File::open(path).map_err(|_| "本地附件无法打开".to_owned())?;
    let opened = file.metadata().map_err(|_| "无法确认打开的附件类型".to_owned())?;
    if !opened.is_file() || opened.len() > MAX_DOCUMENT_BYTES { return Err("打开的附件不是受支持的本地文件".into()); }
    let mut bytes = Vec::new();
    file.take(MAX_DOCUMENT_BYTES + 1).read_to_end(&mut bytes).map_err(|_| "本地附件读取失败".to_owned())?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES { return Err("附件超过读取大小上限".into()); }
    Ok(bytes)
}
