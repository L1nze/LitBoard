//! EPUB spine 章节、关联样式表与目录大纲加载辅助。

use crate::container::EpubArchive;
use crate::package::{OpfPackage, parse_ncx_toc, resolve_href};
use crate::xhtml::{extract_css_and_links, extract_text_nodes, xhtml_to_text};
use crate::{EpubChapter, EpubError};
use litboard_reader_core::OutlineNode;

/// 加载全部 spine 章节正文与关联 CSS 样式。
pub(crate) fn load_chapters(
    archive: &EpubArchive,
    opf_path: &str,
    pkg: &OpfPackage,
) -> Result<Vec<EpubChapter>, EpubError> {
    let mut chapters = Vec::new();
    for (spine_index, item) in pkg.spine.iter().enumerate() {
        let Some(manifest) = pkg.manifest.get(&item.idref) else {
            continue;
        };
        let href = resolve_href(opf_path, &manifest.href)?;
        let xhtml = archive.read_text(&href)?.unwrap_or_default();
        let plain_text = xhtml_to_text(&xhtml);
        let text_nodes = extract_text_nodes(&xhtml);
        let (inline_css, css_links) = extract_css_and_links(&xhtml);
        let mut stylesheets = inline_css;
        for link in css_links {
            if let Ok(css_path) = resolve_href(&href, &link)
                && let Ok(Some(css)) = archive.read_text(&css_path)
            {
                stylesheets.push(css);
            }
        }
        chapters.push(EpubChapter {
            spine_index,
            id: item.idref.clone(),
            href,
            xhtml,
            plain_text,
            stylesheets,
            text_nodes,
        });
    }
    Ok(chapters)
}

/// 加载目录（优先 NCX，缺失时按章节标题回落）。
pub(crate) fn load_outline(
    archive: &EpubArchive,
    opf_path: &str,
    pkg: &OpfPackage,
    chapters: &[EpubChapter],
) -> Result<Vec<OutlineNode>, EpubError> {
    if let Some(ncx_href) = &pkg.ncx_href {
        let ncx_path = resolve_href(opf_path, ncx_href)?;
        if let Some(ncx_xml) = archive.read_text(&ncx_path)? {
            let mut nodes = parse_ncx_toc(&ncx_xml, &ncx_path)?;
            bind_outline_pages(&mut nodes, chapters);
            if !nodes.is_empty() {
                return Ok(nodes);
            }
        }
    }
    Ok(chapters
        .iter()
        .map(|c| OutlineNode {
            title: format!("Chapter {}", c.spine_index + 1),
            page: Some(c.spine_index),
            href: c.href.clone(),
            children: Vec::new(),
        })
        .collect())
}

/// 将目录节点中的 `href` 绑定到 0 基 spine 章节索引。
fn bind_outline_pages(nodes: &mut [OutlineNode], chapters: &[EpubChapter]) {
    for node in nodes {
        let base = node.href.split('#').next().unwrap_or("");
        node.page = chapters.iter().position(|c| c.href == base);
        bind_outline_pages(&mut node.children, chapters);
    }
}
