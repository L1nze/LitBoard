//! 一次打开、逐页读取。保留原始版面供建条，调研、索引和精读统一读结构化正文。
use crate::{BuiltinPdfBackend, PdfBackend, PdfMetadata, PdfSysError, RawTextLine, init_pdfium, research_text};
use crate::pdfium_extract::{extract_metadata, extract_page_text_lines, map_pdfium_err};
use pdfium_render::prelude::{PdfDocument, PdfPage, PdfPageIndex};
use std::cell::RefCell;

enum Engine<'a> {
    Native(Box<PdfDocument<'a>>),
    Builtin(BuiltinPdfBackend,u64),
}

/// 只读正文文档，在发起解析的线程中使用。
pub struct PdfTextSource<'a> {
    engine: Engine<'a>,
    count: usize,
    recent: RefCell<Option<(usize,String)>>,
}

impl PdfTextSource<'static> {
    /// 转交文件缓冲区，长文精读无需再复制整个文件。
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self,PdfSysError> {
        if let Ok((pdfium,_))=init_pdfium() {
            let doc=pdfium.load_pdf_from_byte_vec(bytes,None).map_err(map_pdfium_err)?;
            return Ok(Self::native(doc));
        }
        Self::fallback(&bytes)
    }
}

impl<'a> PdfTextSource<'a> {
    /// 借用已有缓冲区，不创建渲染缓存或书签树。
    pub fn open(bytes:&'a [u8])->Result<Self,PdfSysError> {
        if let Ok((pdfium,_))=init_pdfium() {
            let doc=pdfium.load_pdf_from_byte_slice(bytes,None).map_err(map_pdfium_err)?;
            return Ok(Self::native(doc));
        }
        Self::fallback(bytes)
    }

    /// 记录页数后复用同一文档。
    fn native(doc:PdfDocument<'a>)->Self {
        Self {count:doc.pages().len() as usize,engine:Engine::Native(Box::new(doc)),recent:Default::default()}
    }

    /// 无 PDFium 时使用原有轻量解析器。
    fn fallback(bytes:&[u8])->Result<Self,PdfSysError> {
        let backend=BuiltinPdfBackend::new();
        let id=backend.open_document(bytes)?;
        let count=backend.page_count(id)?;
        Ok(Self {count,engine:Engine::Builtin(backend,id),recent:Default::default()})
    }

    /// 文档页数包含无文字层的页面。
    pub fn page_count(&self)->usize { self.count }

    /// 读取正式元数据，不从正文猜测字段。
    pub fn metadata(&self)->Result<PdfMetadata,PdfSysError> {
        match &self.engine {
            Engine::Native(doc)=>Ok(extract_metadata(doc)),
            Engine::Builtin(backend,id)=>backend.metadata(*id),
        }
    }

    /// 仅保留最近一页，避免校验续读位置后重复抽字。
    pub fn page_text(&self,index:usize)->Result<String,PdfSysError> {
        if let Some((i,t))=self.recent.borrow().as_ref() && *i==index {return Ok(t.clone());}
        let text=self.read(index,false)?.0;
        if text.len()<=256*1024 { *self.recent.borrow_mut()=Some((index,text.clone())); }
        Ok(text)
    }

    /// 重导已索引的同一 PDF 时只校对前几页元数据。
    pub fn layout_only(&self,index:usize)->Result<Vec<RawTextLine>,PdfSysError> {
        if index>=self.count {return Err(PdfSysError::PageOutOfBounds {index,total:self.count});}
        match &self.engine {
            Engine::Native(doc)=>{
                let i=PdfPageIndex::try_from(index).map_err(|_|PdfSysError::PageOutOfBounds{index,total:self.count})?;
                let page=doc.pages().get(i).map_err(map_pdfium_err)?;
                extract_page_text_lines(&page)
            }
            Engine::Builtin(backend,id)=>backend.page_text_lines(*id,index),
        }
    }

    /// 同一次打开的页面可同时返回原始版面和调研正文。
    pub fn read(&self,index:usize,layout:bool)->Result<(String,Vec<RawTextLine>),PdfSysError> {
        if index>=self.count {return Err(PdfSysError::PageOutOfBounds {index,total:self.count});}
        match &self.engine {
            Engine::Native(doc)=>{
                let i=PdfPageIndex::try_from(index).map_err(|_|PdfSysError::PageOutOfBounds{index,total:self.count})?;
                let page=doc.pages().get(i).map_err(map_pdfium_err)?;
                read_native(&page,layout)
            }
            Engine::Builtin(backend,id)=>{
                let lines=backend.page_text_lines(*id,index)?;
                Ok((research_text::research_page_text(&lines),if layout {lines} else {vec![]}))
            }
        }
    }

    /// 读取指定页面的外部超链接 URI（供 DOI / arXiv 识别复用）。
    pub fn page_link_uris(&self, index: usize) -> Vec<String> {
        if index >= self.count { return Vec::new(); }
        let Engine::Native(doc) = &self.engine else { return Vec::new(); };
        let Ok(i) = PdfPageIndex::try_from(index) else { return Vec::new(); };
        let Ok(page) = doc.pages().get(i) else { return Vec::new(); };
        crate::page_links::native(&page, self.count).links.into_iter().filter_map(|link| match link.target {
            crate::LinkTarget::Web(uri) => Some(uri),
            crate::LinkTarget::Page(_, _) => None,
        }).collect()
    }
}

/// 正文提取与元数据版面推断分开，版面异常时保留可用正文。
fn read_native(page:&PdfPage<'_>,layout:bool)->Result<(String,Vec<RawTextLine>),PdfSysError> {
    let text=research_text::native_page(page)?;
    let lines=if layout { extract_page_text_lines(page).unwrap_or_default() } else {vec![]};
    Ok((text,lines))
}
