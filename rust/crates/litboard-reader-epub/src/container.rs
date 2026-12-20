//! 安全 EPUB ZIP 容器加载器：防御路径穿越、解压膨胀炸弹与 DRM 加密检测。

use crate::EpubError;
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// ZIP 解压安全配额（防御路径穿越与膨胀炸弹）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZipSafetyLimits {
    /// 允许的最大 ZIP 条目数。
    pub max_entries: usize,
    /// 单条目解压后最大字节数。
    pub max_entry_bytes: u64,
    /// 整个容器解压后最大累计字节数。
    pub max_total_bytes: u64,
    /// 压缩率上限（仅对超 64 KiB 条目检查，防止高倍膨胀炸弹）。
    pub max_compression_ratio: u64,
}

impl Default for ZipSafetyLimits {
    fn default() -> Self {
        Self {
            max_entries: 4096,
            max_entry_bytes: 32 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_compression_ratio: 100,
        }
    }
}

/// 通过安全校验后的内存 EPUB 归档视图。
pub(crate) struct EpubArchive {
    entries: HashMap<String, Vec<u8>>,
}

impl EpubArchive {
    /// 打开并全量校验 EPUB ZIP 容器（含路径、膨胀炸弹与 DRM 检查）。
    pub(crate) fn open(bytes: &[u8], limits: ZipSafetyLimits) -> Result<Self, EpubError> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| EpubError::NotZip(e.to_string()))?;
        if archive.len() > limits.max_entries {
            return Err(EpubError::ZipBomb(format!(
                "entry count {} exceeds limit {}",
                archive.len(),
                limits.max_entries
            )));
        }
        let mut entries = HashMap::new();
        let mut total_bytes = 0u64;
        for idx in 0..archive.len() {
            let mut file = archive
                .by_index(idx)
                .map_err(|e| EpubError::NotZip(e.to_string()))?;
            let safe_name = sanitize_zip_entry_name(file.name())?;
            if file.is_dir() {
                continue;
            }
            let compressed = file.compressed_size();
            let data = read_capped(&mut file, limits.max_entry_bytes)?;
            check_ratio(data.len() as u64, compressed, limits.max_compression_ratio)?;
            total_bytes = total_bytes.saturating_add(data.len() as u64);
            if total_bytes > limits.max_total_bytes {
                return Err(EpubError::ZipBomb(format!(
                    "total uncompressed size exceeds {}",
                    limits.max_total_bytes
                )));
            }
            entries.insert(safe_name, data);
        }
        check_drm_encryption(&entries)?;
        Ok(Self { entries })
    }

    /// 按规范化内部路径读取 UTF-8 文本文件。
    pub(crate) fn read_text(&self, path: &str) -> Result<Option<String>, EpubError> {
        let norm = sanitize_zip_entry_name(path)?;
        Ok(self
            .entries
            .get(&norm)
            .map(|b| String::from_utf8_lossy(b).into_owned()))
    }
}

/// 校验并规范化 ZIP 条目路径，严格阻止绝对路径、盘符、空字节与 `..` 穿越。
pub(crate) fn sanitize_zip_entry_name(raw: &str) -> Result<String, EpubError> {
    if raw.contains('\0') || raw.starts_with('/') || raw.starts_with('\\') {
        return Err(EpubError::UnsafePath(raw.to_owned()));
    }
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(EpubError::UnsafePath(raw.to_owned()));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

/// 以流式上限读取条目内容，防止伪造 ZIP 头绕过长度校验。
fn read_capped<R: Read>(reader: &mut R, max_bytes: u64) -> Result<Vec<u8>, EpubError> {
    let mut buf = Vec::new();
    let read = reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| EpubError::NotZip(e.to_string()))?;
    if (read as u64) > max_bytes {
        return Err(EpubError::ZipBomb(format!(
            "entry exceeds max_entry_bytes ({max_bytes})"
        )));
    }
    Ok(buf)
}

/// 校验单条目解压膨胀比。
fn check_ratio(uncompressed: u64, compressed: u64, max_ratio: u64) -> Result<(), EpubError> {
    if uncompressed <= 64 * 1024 {
        return Ok(());
    }
    let denom = compressed.max(1);
    if uncompressed / denom > max_ratio {
        return Err(EpubError::ZipBomb(format!(
            "compression ratio {}x exceeds limit {}x",
            uncompressed / denom,
            max_ratio
        )));
    }
    Ok(())
}

/// 检测 `META-INF/encryption.xml` 中的 DRM 加密载荷（逐块校验，防止字体混淆与 DRM 混用绕过）。
fn check_drm_encryption(entries: &HashMap<String, Vec<u8>>) -> Result<(), EpubError> {
    let Some(raw) = entries.get("META-INF/encryption.xml") else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(raw);
    let mut blocks = text.split("<EncryptedData");
    let _header = blocks.next();
    for block in blocks {
        let end = block.find("</EncryptedData>").unwrap_or(block.len());
        let segment = &block[..end];
        let is_font_obfuscation = segment.contains("idpf.org/2008/embedding")
            || segment.contains("ns.adobe.com/pdf/enc#RC");
        if !is_font_obfuscation {
            return Err(EpubError::Encrypted);
        }
    }
    if text.contains(":EncryptedData") {
        let mut ns_blocks = text.split(":EncryptedData");
        let _h = ns_blocks.next();
        for block in ns_blocks {
            let end = block.find("EncryptedData>").unwrap_or(block.len());
            let segment = &block[..end];
            let is_font_obfuscation = segment.contains("idpf.org/2008/embedding")
                || segment.contains("ns.adobe.com/pdf/enc#RC");
            if !is_font_obfuscation {
                return Err(EpubError::Encrypted);
            }
        }
    }
    Ok(())
}

/// 从 `META-INF/container.xml` 提取 OPF 根路径。
pub fn opf_path_from_container(container_xml: &str) -> Option<String> {
    let lower = container_xml.to_ascii_lowercase();
    let idx = lower.find("full-path")?;
    let rest = &container_xml[idx + 9..];
    let eq = rest.find('=')?;
    let after_eq = rest[eq + 1..].trim_start();
    let quote = after_eq.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &after_eq[1..];
    let end = body.find(quote)?;
    let path = body[..end].trim();
    if path.is_empty() {
        None
    } else {
        Some(path.to_owned())
    }
}

/// 样例 EPUB 章节构建描述。
#[derive(Debug, Clone)]
pub struct SampleEpubChapter {
    /// manifest 项 ID。
    pub id: String,
    /// 章节目录标题。
    pub title: String,
    /// 章节正文 HTML 片段。
    pub body_html: String,
    /// 章节样式 CSS。
    pub css: String,
}

impl SampleEpubChapter {
    /// 创建样例章节描述。
    pub fn new(id: &str, title: &str, body_html: &str, css: &str) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            body_html: body_html.to_owned(),
            css: css.to_owned(),
        }
    }
}

/// 构造标准 EPUB 归档字节流，供隔离测试与回归验证使用。
pub fn build_sample_epub(title: &str, chapters: &[SampleEpubChapter]) -> Vec<u8> {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_owned(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_owned(),
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec(),
        ),
    ];
    let mut manifest = String::from(r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#);
    let mut spine = String::new();
    let mut nav_points = String::new();
    for (idx, ch) in chapters.iter().enumerate() {
        let href = format!("text/{}.xhtml", ch.id);
        let css_link = if ch.css.is_empty() {
            String::new()
        } else {
            let css_href = format!("styles/{}.css", ch.id);
            files.push((format!("OEBPS/{css_href}"), ch.css.as_bytes().to_vec()));
            format!(r#"<link rel="stylesheet" href="../{css_href}"/>"#)
        };
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{}</title>{css_link}</head><body>{}</body></html>"#,
            ch.title, ch.body_html
        );
        files.push((format!("OEBPS/{href}"), xhtml.into_bytes()));
        manifest.push_str(&format!(r#"<item id="{}" href="{href}" media-type="application/xhtml+xml"/>"#, ch.id));
        spine.push_str(&format!(r#"<itemref idref="{}"/>"#, ch.id));
        nav_points.push_str(&format!(
            r#"<navPoint id="np{}" playOrder="{}"><navLabel><text>{}</text></navLabel><content src="{href}"/></navPoint>"#,
            idx + 1, idx + 1, ch.title
        ));
    }
    let opf = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title><dc:creator>LitBoard</dc:creator><dc:language>zh-CN</dc:language></metadata><manifest>{manifest}</manifest><spine toc="ncx">{spine}</spine></package>"#
    );
    let ncx = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap>{nav_points}</navMap></ncx>"#
    );
    files.push(("OEBPS/content.opf".to_owned(), opf.into_bytes()));
    files.push(("OEBPS/toc.ncx".to_owned(), ncx.into_bytes()));
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    build_raw_zip(&refs)
}

/// 打包原始条目为 Deflate ZIP 字节流。
pub(crate) fn build_raw_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for &(name, data) in entries {
            let _ = writer.start_file(name, opts);
            let _ = writer.write_all(data);
        }
        let _ = writer.finish();
    }
    cursor.into_inner()
}
