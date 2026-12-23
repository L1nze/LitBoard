//! 按 XHTML 文档顺序解析文字、表格和归档内图片。
#![forbid(unsafe_code)]
use crate::{container::EpubArchive, package::resolve_href, xhtml::decode_html_entities};
use quick_xml::{Reader, events::{Event, BytesStart}};
use std::sync::Arc;

/// 行内样式。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    /// 文本。
    pub text: String,
    /// 粗体。
    pub bold: bool,
    /// 斜体。
    pub italic: bool,
    /// 代码。
    pub code: bool,
    /// 链接地址，仅供展示。
    pub link: Option<Arc<str>>,
}

/// 章节语义块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// 层级标题。
    Heading(u8, String),
    /// 行内片段。
    Paragraph(Vec<InlineSpan>),
    /// 列表项。
    ListItem(String),
    /// 引用。
    Quote(String),
    /// 二维表格。
    Table(Vec<Vec<String>>),
    /// 本书内的位图。
    Image {
        /// 备用文本。
        alt: String,
        /// 解码像素。
        rgba_bytes: Arc<[u8]>,
        /// 宽度。
        width: u32,
        /// 高度。
        height: u32,
    },
}

impl Block {
    /// 用于选区定位的文本。
    pub fn text(&self) -> String {
        match self {
            Self::Heading(_,s) | Self::Quote(s) | Self::ListItem(s) => s.clone(),
            Self::Paragraph(spans) => spans.iter().map(|s| s.text.as_str()).collect(),
            Self::Image { .. } => String::new(),
            Self::Table(rows) => rows.iter().flatten().cloned().collect::<Vec<_>>().join(" "),
        }
    }
}

/// 解析属性值。
fn attr(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    let a = tag.attributes().flatten().find(|a| a.key.as_ref() == key)?;
    Some(decode_html_entities(&a.value))
}

/// 限制整书解码预算并拒绝外部资源。
fn picture(tag: &BytesStart<'_>, archive: &EpubArchive, href: &str, budget: &mut usize) -> Option<Block> {
    let path = resolve_href(href, &attr(tag, "src")?).ok()?;
    let bytes = archive.entries.get(&path)?;
    if *budget < 4 || bytes.len() > 16 << 20 { return None; }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    if width > 8192 || height > 8192 { return None; }
    let size = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if size > *budget || size > 16 << 20 || size == 0 { return None; }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(48 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?.into_rgba8();
    if img.dimensions() != (width, height) { return None; }
    *budget -= size;
    Some(Block::Image { alt: attr(tag,"alt").unwrap_or_default(), width, height, rgba_bytes: img.into_raw().into() })
}

#[derive(Default)]
struct Parser {
    stack: Vec<(String, Option<Arc<str>>)>,
    spans: Vec<InlineSpan>,
    rows: Vec<Vec<String>>,
    blocks: Vec<Block>,
}

impl Parser {
    /// 判断是否处于某个标签内。
    fn has(&self, name: &str) -> bool { self.stack.iter().any(|(s,_)| s == name) }

    /// 将文本附着于当前行内样式。
    fn text(&mut self, text: String) {
        if ["head","script","style","svg"].iter().any(|t| self.has(t)) { return; }
        self.spans.push(InlineSpan {
            text, bold: self.has("b") || self.has("strong"), italic: self.has("i") || self.has("em"),
            code: self.has("code"), link: self.stack.iter().rev().find_map(|(_,link)| link.clone()),
        });
    }

    /// 结束当前段落或单元格。
    fn flush(&mut self) {
        let spans = std::mem::take(&mut self.spans);
        let raw: String = spans.iter().map(|s| s.text.as_str()).collect();
        let text = raw.trim().to_owned();
        if self.has("td") || self.has("th") {
            if let Some(row) = self.rows.last_mut() { row.push(text); }
            return;
        }
        if text.is_empty() { return; }
        let block = if self.has("li") { Block::ListItem(text) }
            else if self.has("blockquote") { Block::Quote(text) }
            else if let Some(level) = (1..=6).find(|n| self.has(&format!("h{n}"))) { Block::Heading(level,text) }
            else { Block::Paragraph(spans) };
        self.blocks.push(block);
    }

    /// 在块边界合并片段。
    fn boundary(&mut self, name: &str, end: bool) {
        if matches!(name,"p"|"div"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6"|"blockquote"|"li"|"td"|"th"|"table"|"img"|"br") {
            self.flush();
        }
        if name == "tr" && !end { self.rows.push(Vec::new()); }
        if name == "table" && end { self.blocks.push(Block::Table(std::mem::take(&mut self.rows))); }
    }
}

/// 遍历文档，保留已成功解析的块。
pub(crate) fn parse(xml: &str, archive: &EpubArchive, href: &str, budget: &mut usize) -> Vec<Block> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut p = Parser::default();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                if p.stack.len() >= 128 { break; }
                let name = tag.local_name().as_ref().to_lowercase();
                p.boundary(&name,false);
                if name == "img" && let Some(img) = picture(&tag,archive,href,budget) { p.blocks.push(img); }
                p.stack.push((name, attr(&tag,"href").map(Arc::from)));
            }
            Ok(Event::End(tag)) => {
                p.boundary(&tag.local_name().as_ref().to_lowercase(),true);
                p.stack.pop();
            }
            Ok(Event::Text(v)) => p.text(v.as_ref().to_owned()),
            Ok(Event::GeneralRef(v)) => p.text(decode_html_entities(&format!("&{};",v.as_ref()))),
            Ok(Event::Eof) | Err(_) => break,
            _ => (),
        }
    }
    p.flush();
    p.blocks
}

/// 仅解码归档内图片并遵守总像素预算。
#[test]
fn embedded_image() {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(4,3).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let zip = crate::container::build_raw_zip(&[("img.png", bytes.get_ref())]);
    let archive = EpubArchive::open(&zip, Default::default()).unwrap();
    let mut budget = 48;
    let blocks = parse(r#"<img alt="图" src="img.png"/><img src="https://example.org/img.png"/>"#,
        &archive, "test.xhtml", &mut budget);
    assert!(matches!(&blocks[..], [Block::Image { width: 4, height: 3, alt, .. }] if alt=="图"));
    assert_eq!(budget,0);
}

/// 细长位图与归档外引用不得触发解码。
#[test]
fn rejects_oversized_or_external_images() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(8193, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let zip = crate::container::build_raw_zip(&[("huge.png", png.get_ref())]);
    let archive = EpubArchive::open(&zip, Default::default()).unwrap();
    let mut budget = 64 << 20;
    for src in ["huge.png", "../huge.png", "%2e%2e/huge.png", "https://localhost/file"] {
        let xml = format!("<img src='{src}'/>");
        assert!(parse(&xml, &archive, "a.xhtml", &mut budget).is_empty());
    }
    assert_eq!(budget, 64 << 20);
}

/// 批量注释及相似前缀不应干扰正文。
#[test]
fn hidden_markup() {
    let xml = format!("<header>标题</header><script>隐藏</script>{}正文", "<!--注释-->".repeat(10000));
    assert_eq!(crate::xhtml_to_text(&xml), "标题 正文");
}
