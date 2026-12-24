//! Word 本地图片嵌入，只解析 note-assets 目录下用户选中的笔记资源。

use std::fs::File;
use std::io::Read;
use std::path::{Component, Path};

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

pub(super) struct Media {
    pub(super) name: String,
    pub(super) bytes: Vec<u8>,
    relation: String,
}

pub(super) struct Images<'a> {
    config: Option<&'a Path>,
    media: Vec<Media>,
}

impl<'a> Images<'a> {
    /// 初始化笔记图片资源容器及配置目录引用。
    pub(super) fn new(config: Option<&'a Path>) -> Self { Self { config, media: Vec::new() } }

    /// 提供已收集的Word内嵌图片部件供封包使用。
    pub(super) fn parts(&self) -> &[Media] { &self.media }

    /// 生成Word正文到内嵌图片的关系描述。
    pub(super) fn relationships(&self) -> String {
        let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
        for part in &self.media {
            xml.push_str(&format!(r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{}"/>"#, part.relation, part.name.trim_start_matches("word/")));
        }
        xml.push_str("</Relationships>");
        xml
    }

    /// 将受管位图嵌入 Word，失败时返回占位原因。
    pub(super) fn drawing(&mut self, relative: &str) -> Result<String, &'static str> {
        let bytes = self.config.and_then(|config| read_note_asset(config, relative))
            .ok_or("无法读取受管图片")?;
        let (ext, width, height) = image_dimensions(&bytes).ok_or_else(|| unsupported_image(relative, &bytes))?;
        let n = self.media.len() + 1;
        let relation = format!("rIdImg{n}");
        let name = format!("word/media/image{n}.{ext}");
        let scale = (600.0 / f64::from(width.max(height))).min(1.0);
        let cx = (f64::from(width) * scale * 9525.0) as u64;
        let cy = (f64::from(height) * scale * 9525.0) as u64;
        self.media.push(Media { name, bytes, relation: relation.clone() });
        Ok(drawing_xml(n, &relation, cx, cy))
    }
}

/// 仅读取受管区内有大小上限的普通文件。
fn read_note_asset(config: &Path, relative: &str) -> Option<Vec<u8>> {
    if !local_config(config) { return None; }
    let path = Path::new(relative);
    let mut components = path.components();
    if relative.contains(':') || components.next() != Some(Component::Normal("note-assets".as_ref()))
        || !components.all(|part| matches!(part, Component::Normal(_))) { return None; }
    let config = config.canonicalize().ok()?;
    if !local_config(&config) { return None; }
    let root = config.join("note-assets");
    let mut candidate = config;
    for component in path.components() {
        candidate.push(component.as_os_str());
        if redirected(&candidate.symlink_metadata().ok()?) { return None; }
    }
    let canonical = candidate.canonicalize().ok()?;
    if !canonical.starts_with(&root) || !canonical.metadata().ok()?.is_file() { return None; }
    let mut bytes = Vec::new();
    File::open(canonical).ok()?.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_IMAGE_BYTES).then_some(bytes)
}

/// 排除 Windows 共享路径和设备路径。
fn local_config(path: &Path) -> bool {
    use std::path::Prefix;
    match path.components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    }
}

/// 禁止受管资源通过链接或重解析点重定向。
fn redirected(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// 解释无安全兼容转换的图片格式。
fn unsupported_image(path: &str, data: &[u8]) -> &'static str {
    let ext = Path::new(path).extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    if ext.eq_ignore_ascii_case("svg") { "SVG 未嵌入（可能含活动内容）" }
    else if ext.eq_ignore_ascii_case("webp") || data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        "WebP 未嵌入（无法转换为兼容位图）"
    } else { "图片格式不支持或文件已损坏" }
}

/// 识别可嵌入的位图并提取有效像素尺寸。
fn image_dimensions(data: &[u8]) -> Option<(&'static str, u32, u32)> {
    let (ext, w, h) = if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16) == Some(b"IHDR") {
        ("png", u32::from_be_bytes(data.get(16..20)?.try_into().ok()?), u32::from_be_bytes(data.get(20..24)?.try_into().ok()?))
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        let (w, h) = gif_dimensions(data)?;
        ("gif", w, h)
    } else {
        let (w, h) = jpeg_dimensions(data)?;
        ("jpeg", w, h)
    };
    (w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 100_000_000).then_some((ext, w, h))
}

/// 读取 GIF 逻辑屏幕尺寸并检查文件尾。
fn gif_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 14 || data.last() != Some(&0x3b) { return None; }
    let w = u16::from_le_bytes(data[6..8].try_into().ok()?);
    let h = u16::from_le_bytes(data[8..10].try_into().ok()?);
    Some((u32::from(w), u32::from(h)))
}

/// JPEG SOF 段中的像素尺寸。
fn jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(&[0xff, 0xd8]) { return None; }
    let mut at = 2;
    while at < data.len() {
        if data.get(at) != Some(&0xff) { return None; }
        at += data[at..].iter().take_while(|&&x| x == 0xff).count();
        let marker = *data.get(at)?;
        at += 1;
        if marker == 0xda || marker == 0xd9 { return None; }
        let len = usize::from(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
        if len < 2 || at + len > data.len() { return None; }
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let h = u32::from(u16::from_be_bytes(data.get(at + 3..at + 5)?.try_into().ok()?));
            let w = u32::from(u16::from_be_bytes(data.get(at + 5..at + 7)?.try_into().ok()?));
            return Some((w, h));
        }
        at += len;
    }
    None
}

/// 生成指定尺寸和图片关系标识的Word绘图标记。
fn drawing_xml(id: usize, rel: &str, cx: u64, cy: u64) -> String {
    format!(r#"<w:r><w:drawing><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Picture {id}"/>
<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic>
<pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#)
}
