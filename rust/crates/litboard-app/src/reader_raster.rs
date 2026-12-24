//! 每个 PDF 标签独立串行渲染，跳过过期请求，优先显示目标页。
#![forbid(unsafe_code)]

use crate::reader_services::{detect_scanned_no_text, render_doc_styled_bitmap_dpr};
use crate::source_link::SourcePosition;
use crate::tools_bridge::LoadedReaderDoc;
use cpui::{Bitmap, Waker};
use litboard_reader_pdf::PdfDocument;
use litboard_ui::{ReaderFindState, reader_types::{ReaderImageSource, ReaderPaperTheme, ReaderPdfPage}};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

pub(super) enum Update {
    Open(Box<LoadedReaderDoc>, Vec<[f64; 4]>),
    Bitmap(usize, Bitmap, Option<ReaderPdfPage>),
    Details(String, [f64; 4], ReaderFindState, Vec<[f64; 4]>),
    Thumb(usize, Bitmap),
    Scanned(bool),
    Skipped(usize),
    Error(String),
    Done,
}

pub(super) struct Request {
    pub doc: LoadedReaderDoc,
    pub index: usize,
    pub zoom: u16,
    pub dpr: u16,
    pub rotation: u16,
    pub theme: ReaderPaperTheme,
    pub pages: Vec<usize>,
    pub root: Option<PathBuf>,
    pub images: Vec<(usize, Vec<ReaderImageSource>)>,
    pub thumbs: Vec<usize>,
    pub find: Option<ReaderFindState>,
    pub scan: bool,
}

pub(crate) struct PdfJob {
    queue: Sender<(Request, Sender<Update>)>,
    pub(super) results: Receiver<Update>,
    pub(super) busy: bool,
    pub(super) scanned: bool,
    pub(super) failed: Vec<usize>,
    pub(crate) pending_source: Option<SourcePosition>,
}

impl PdfJob {
    /// 创建只属于此标签的渲染线程。
    pub(super) fn start(path: PathBuf, waker: Waker) -> std::io::Result<Self> {
        let (queue, commands) = mpsc::channel::<(Request, Sender<Update>)>();
        let (tx, results) = mpsc::channel();
        std::thread::Builder::new().name("reader-pdf".into()).spawn(move || {
            let opened = open(path).unwrap_or_else(Update::Error);
            if tx.send(opened).is_err() { return; }
            waker.wake();
            drop(tx);
            while let Ok(first) = commands.recv() {
                let (request, out) = commands.try_iter().last().unwrap_or(first);
                request.run(&out, &waker);
                if out.send(Update::Done).is_ok() { waker.wake(); }
            }
        })?;
        Ok(Self { queue, results, busy: true, scanned: false, failed: Vec::new(), pending_source: None })
    }

    /// 替换接收端，旧请求不可再更新界面。
    pub(super) fn submit(&mut self, request: Request) {
        let (tx, rx) = mpsc::channel();
        self.results = rx;
        self.busy = true;
        let _ = self.queue.send((request, tx));
    }
}

/// 后台打开文件并读取页面占位尺寸。
fn open(path: PathBuf) -> Result<Update, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("无法读取本地附件：{e}"))?;
    let pdf = PdfDocument::open(&bytes).map_err(|e| format!("无法解析 PDF：{e}"))?;
    let doc = LoadedReaderDoc::Pdf(pdf, Some(path));
    if doc.page_count() == 0 { return Err("PDF 没有可读页面".into()); }
    let bounds = doc.all_page_bounds();
    Ok(Update::Open(Box::new(doc), bounds))
}

impl Request {
    /// 先发当前页，文字、预取和缩略图随后补齐。
    fn run(mut self, out: &Sender<Update>, waker: &Waker) {
        if self.pages.contains(&self.index) && !self.render(self.index, out) { return; }
        waker.wake();
        if let Some(find) = self.find.take() {
            let text = self.doc.page_text(self.index);
            let bounds = self.doc.page_bounds(self.index);
            let hits = self.doc.find_rects(self.index, &find);
            if out.send(Update::Details(text, bounds, find, hits)).is_err() { return; }
        }
        if self.scan && out.send(Update::Scanned(detect_scanned_no_text(&self.doc))).is_err() { return; }
        for &page in &self.pages {
            if page != self.index && !self.render(page, out) { return; }
        }
        let LoadedReaderDoc::Pdf(pdf, _) = &self.doc else { return };
        for &page in &self.thumbs {
            let Ok(b) = pdf.render_thumbnail(page, 96) else { continue };
            if let Some(bmp) = Bitmap::from_rgba(b.width, b.height, b.rgba)
                && out.send(Update::Thumb(page, bmp)).is_err() { return; }
        }
    }

    /// 渲染一页并检测接收方是否已切换。
    fn render(&self, page: usize, out: &Sender<Update>) -> bool {
        let bitmap = render_doc_styled_bitmap_dpr(&self.doc, page, self.zoom, self.dpr, self.rotation, self.theme);
        match bitmap {
            Some(b) => {
                let images = self.images.iter().find(|(p, _)| *p == page).map_or(&[][..], |(_, list)| list.as_slice());
                let data = super::surface::page(&self.doc, page, self.rotation, self.root.as_deref(), images);
                out.send(Update::Bitmap(page, b, data)).is_ok()
            }
            None if page == self.index => out.send(Update::Error(format!("无法渲染第 {} 页", page + 1))).is_ok(),
            None => out.send(Update::Skipped(page)).is_ok(),
        }
    }
}
