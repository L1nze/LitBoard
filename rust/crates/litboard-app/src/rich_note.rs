//! 旧富文本笔记的只读投影与首次正文编辑迁移。

mod citation;
mod html;
mod render;

use litboard_model::{NoteSnapshot, PaperSnapshot};
use std::borrow::Cow;

struct Render<'a> {
    note: &'a NoteSnapshot,
    papers: &'a [&'a PaperSnapshot],
    incomplete: bool,
}

/// 识别 HTML 正文，兼容旧版纯文本富笔记。
pub(crate) fn is_html(note: &NoteSnapshot) -> bool {
    matches!(note.format.as_str(), "richtext" | "html") && note.content.contains('<')
}

/// 只在编辑、预览和导出时生成 Markdown。
pub(crate) fn markdown<'a>(note: &'a NoteSnapshot, papers: &[&PaperSnapshot]) -> Cow<'a, str> {
    if !is_html(note) { return Cow::Borrowed(&note.content); }
    let (root, incomplete) = html::parse(&note.content);
    let mut render = Render { note, papers, incomplete };
    let body = render.children(&root);
    let mut result = body.trim().to_owned();
    if render.incomplete {
        result.push_str("\n\n> 部分富文本内容无法完整显示，原始 HTML 已保留。");
    }
    Cow::Owned(result)
}

/// 按编辑器投影比较正文，元数据变更保留原文。
pub(crate) fn edit(note: &mut NoteSnapshot, content: &str, papers: &[&PaperSnapshot]) {
    if note.content == content || markdown(note, papers) == content { return; }
    if is_html(note) {
        let original = std::mem::take(&mut note.content);
        match note.source_html.as_ref() {
            None => note.source_html = Some(original),
            Some(source) if source != &original => archive(note, original),
            _ => {}
        }
        note.format = "markdown".into();
    }
    note.content = content.to_owned();
}

/// 保留已有导入来源和编辑前的完整富文本。
fn archive(note: &mut NoteSnapshot, original: String) {
    let meta = note.source_meta.get_or_insert_default();
    let mut key = "litboardOriginalHtml".to_owned();
    while meta.contains_key(&key) { key.push('_'); }
    meta.insert(key, original.into());
}

/// 获取当前文献库内的引用匹配范围。
pub(crate) fn sources(papers: &[PaperSnapshot]) -> Vec<&PaperSnapshot> {
    papers.iter().filter(|p| p.deleted_at.is_none()).collect()
}
