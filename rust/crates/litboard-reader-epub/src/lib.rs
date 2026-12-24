//! 纯 Rust EPUB 阅读器引擎：安全解压 ZIP、解析 OPF/Spine/NCX/XHTML/CSS、CFI 回退与批注恢复。

#![forbid(unsafe_code)]

mod cfi;
mod container;
mod loader;
pub mod blocks;
mod package;
mod research;
mod search;
mod xhtml;

pub use cfi::{
    AnchorRange, ResolutionSource, ResolvedLocation, build_chapter_cfi, cfi_sort_key, compare_cfi,
    find_anchor_range, resolve_location,
};
pub use container::{SampleEpubChapter, ZipSafetyLimits, build_sample_epub, opf_path_from_container};
pub use package::{ManifestItem, OpfPackage, SpineItem, parse_ncx_toc, parse_opf, resolve_href};
pub use search::{EpubSearchMatch, RestoredEpubAnnotation, restore_annotations, search_chapters};
pub use xhtml::{TextNode, decode_html_entities, extract_css_and_links, extract_text_nodes, xhtml_to_text};

use litboard_reader_core::{
    DocumentSearchHit, OutlineNode, PageBitmap, ReaderAnnotation, ReaderDocument, ReaderError,
    ReaderKind, RenderOptions, SearchFragment, SearchOptions, TextGeometry,
};
use thiserror::Error;

/// EPUB 容器解析与定位错误（对齐既有错误分类）。
#[derive(Debug, Error)]
pub enum EpubError {
    /// 文件不是有效 ZIP 容器。
    #[error("file is not a valid ZIP/EPUB archive: {0}")]
    NotZip(String),
    /// 缺少 container.xml 或 OPF 包文档。
    #[error("missing EPUB container or OPF package: {0}")]
    NoPackage(String),
    /// EPUB 受 DRM 加密保护。
    #[error("EPUB is DRM encrypted")]
    Encrypted,
    /// 检测到非法 ZIP 路径穿越。
    #[error("invalid ZIP entry path: {0}")]
    UnsafePath(String),
    /// 检测到 ZIP 膨胀炸弹或超限资源。
    #[error("ZIP safety limit exceeded: {0}")]
    ZipBomb(String),
    /// 其他解析错误。
    #[error("EPUB parse error: {0}")]
    Parse(String),
}

/// 单个解析完成的 EPUB 章节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubChapter {
    /// 有序富文本块。
    pub blocks: Vec<blocks::Block>,
    /// 0 基 spine 章节索引。
    pub spine_index: usize,
    /// OPF manifest 项 ID。
    pub id: String,
    /// ZIP 内部规范化路径。
    pub href: String,
    /// 原始 XHTML 文本。
    pub xhtml: String,
    /// 抽取后的纯文本（供全文索引与搜索）。
    pub plain_text: String,
    /// 章节内提取的 CSS 样式集合。
    pub stylesheets: Vec<String>,
    /// 章节内有序文本节点序列（供 CFI 与 textAnchor 定位）。
    pub text_nodes: Vec<TextNode>,
}

/// 已打开的 EPUB 文档对象。
#[derive(Debug, Clone)]
pub struct EpubDocument {
    title: String,
    creator: String,
    language: String,
    outline: Vec<OutlineNode>,
    chapters: Vec<EpubChapter>,
}

impl EpubDocument {
    /// 使用默认安全上限打开 EPUB 字节流。
    pub fn open(bytes: &[u8]) -> Result<Self, EpubError> {
        Self::open_with_limits(bytes, ZipSafetyLimits::default())
    }

    /// 使用自定义 ZIP 安全上限打开 EPUB 字节流。
    pub fn open_with_limits(bytes: &[u8], limits: ZipSafetyLimits) -> Result<Self, EpubError> {
        let archive = container::EpubArchive::open(bytes, limits)?;
        let container_xml = archive
            .read_text("META-INF/container.xml")?
            .ok_or_else(|| EpubError::NoPackage("META-INF/container.xml".to_owned()))?;
        let opf_path = opf_path_from_container(&container_xml)
            .ok_or_else(|| EpubError::NoPackage("rootfile full-path missing".to_owned()))?;
        let opf_xml = archive
            .read_text(&opf_path)?
            .ok_or_else(|| EpubError::NoPackage(format!("missing OPF: {opf_path}")))?;
        if opf_xml.len() > 4 << 20 { return Err(EpubError::ZipBomb("清单过大".into())); }
        let pkg = parse_opf(&opf_path, &opf_xml)?;
        let chapters = loader::load_chapters(&archive, &opf_path, &pkg)?;
        let outline = loader::load_outline(&archive, &opf_path, &pkg, &chapters)?;
        Ok(Self {
            title: pkg.title,
            creator: pkg.creator,
            language: pkg.language,
            outline,
            chapters,
        })
    }

    /// 返回作者元数据。
    pub fn creator(&self) -> &str {
        &self.creator
    }

    /// 返回语言元数据。
    pub fn language(&self) -> &str {
        &self.language
    }

    /// 返回全部 spine 章节切片。
    pub fn chapters(&self) -> &[EpubChapter] {
        &self.chapters
    }

    /// 返回全部章节纯文本数组（spine 序 = 页序，供全文索引共用）。
    pub fn chapter_plain_texts(&self) -> Vec<String> {
        self.chapters.iter().map(|c| c.plain_text.clone()).collect()
    }

    /// 供调研阅读使用的章节正文，保留明确的公式与表格结构。
    pub fn research_page_text(&self, page_index: usize) -> Result<String, ReaderError> {
        let chapter = self.chapters.get(page_index).ok_or(ReaderError::PageOutOfBounds {
            index: page_index,
            total: self.chapters.len(),
        })?;
        Ok(research::extract(&chapter.xhtml))
    }

    /// 供调研索引使用的结构化章节正文，顺序与 spine 一致。
    pub fn research_chapter_texts(&self) -> Vec<String> {
        self.chapters.iter().map(|chapter| research::extract(&chapter.xhtml)).collect()
    }

    /// 按 CFI -> textAnchor -> 章节定位兜底链解析目标位置。
    pub fn resolve_location(
        &self,
        cfi: Option<&str>,
        text_anchor: Option<&litboard_reader_core::TextAnchor>,
        fallback_chapter: Option<usize>,
    ) -> ResolvedLocation {
        resolve_location(&self.chapters, cfi, text_anchor, fallback_chapter)
    }

    /// 批量恢复 EPUB 批注定位（含旧 CFI 自动回退）。
    pub fn restore_annotations(&self, annotations: &[ReaderAnnotation]) -> Vec<RestoredEpubAnnotation> {
        restore_annotations(&self.chapters, annotations)
    }
}

impl ReaderDocument for EpubDocument {
    fn kind(&self) -> ReaderKind {
        ReaderKind::Epub
    }

    fn page_count(&self) -> usize {
        self.chapters.len()
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn outline(&self) -> Result<Vec<OutlineNode>, ReaderError> {
        Ok(self.outline.clone())
    }

    fn page_text_geometry(&self, page_index: usize) -> Result<TextGeometry, ReaderError> {
        let ch = self.chapters.get(page_index).ok_or(ReaderError::PageOutOfBounds {
            index: page_index,
            total: self.chapters.len(),
        })?;
        xhtml::build_chapter_geometry(ch.spine_index, &ch.plain_text)
    }

    fn page_plain_text(&self, page_index: usize) -> Result<String, ReaderError> {
        let ch = self.chapters.get(page_index).ok_or(ReaderError::PageOutOfBounds {
            index: page_index,
            total: self.chapters.len(),
        })?;
        Ok(ch.plain_text.clone())
    }

    fn render_page(
        &self,
        page_index: usize,
        options: RenderOptions,
    ) -> Result<PageBitmap, ReaderError> {
        if page_index >= self.chapters.len() {
            return Err(ReaderError::PageOutOfBounds {
                index: page_index,
                total: self.chapters.len(),
            });
        }
        let scale = options.scale.max(0.5);
        let w = (600.0 * scale).round().max(1.0) as u32;
        let h = (800.0 * scale).round().max(1.0) as u32;
        let rgba = vec![255u8; (w as usize) * (h as usize) * 4];
        PageBitmap::new(w, h, rgba, 1.0, options.rotation)
    }

    fn search(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<DocumentSearchHit>, ReaderError> {
        let texts = self.chapter_plain_texts();
        let matches = search_chapters(&texts, query, options.case_sensitive, options.limit);
        let hits = matches
            .into_iter()
            .map(|m| {
                let cfi = build_chapter_cfi(m.spine_index, &self.chapters[m.spine_index].id, m.offset, m.offset + m.exact.chars().count());
                DocumentSearchHit {
                    page_index: m.spine_index,
                    page: m.spine_index + 1,
                    count: 1,
                    text: m.exact.clone(),
                    excerpt: m.excerpt,
                    fragments: vec![SearchFragment {
                        item_index: 0,
                        start: m.offset,
                        end: m.offset + m.exact.chars().count(),
                    }],
                    cfi: Some(cfi),
                    text_anchor: Some(litboard_reader_core::TextAnchor {
                        exact: m.exact,
                        prefix: m.prefix,
                        suffix: m.suffix,
                        offset: Some(m.offset),
                    }),
                }
            })
            .collect();
        Ok(hits)
    }

    fn annotations(&self) -> Result<Vec<ReaderAnnotation>, ReaderError> {
        Ok(Vec::new())
    }
}

/// 打包原始 ZIP（供隔离安全测试构造恶意归档）。
pub fn build_raw_zip_for_test(entries: &[(&str, &[u8])]) -> Vec<u8> {
    container::build_raw_zip(entries)
}
