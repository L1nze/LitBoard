//! 手工合并的相关文献与独立笔记迁移。

#[path = "governance_merge_links.rs"]
mod links;
use links::Redirect;
use litboard_core::dedupe::PaperMergeAliases;
use litboard_model::{NoteSnapshot, PaperSnapshot};

/// 将互链、旧笔记及全库摘录定位迁入主条目。
pub(super) fn merge_related_and_notes(
    base: &mut PaperSnapshot,
    dup: &PaperSnapshot,
    notes: &mut Vec<NoteSnapshot>,
    aliases: &PaperMergeAliases,
    now: i64,
) {
    for rid in &dup.related_ids {
        if rid != base.id.as_str() && !base.related_ids.iter().any(|x| x == rid) {
            base.related_ids.push(rid.clone());
        }
    }
    if !notes.iter().any(|n| n.paper_id == dup.id.as_str())
        && !dup.notes.trim().is_empty() && !base.notes.contains(dup.notes.trim()) {
        notes.push(legacy_merge_note(base, dup, now));
    }
    let redirect = Redirect { base: base.id.as_str(), duplicate: dup.id.as_str(), aliases };
    base.notes = redirect.text(&base.notes);
    for note in notes { redirect_note(note, &redirect, now); }
}

/// 迁移独立及主题笔记的归属、正文和来源文本。
fn redirect_note(note: &mut NoteSnapshot, redirect: &Redirect<'_>, now: i64) {
    let mut changed = false;
    if note.paper_id == redirect.duplicate {
        note.paper_id = redirect.base.to_owned();
        changed = true;
    }
    for text in std::iter::once(&mut note.content)
        .chain(note.source_markdown.iter_mut()).chain(note.source_html.iter_mut()) {
        let next = redirect.text(text);
        if next != *text { *text = next; changed = true; }
    }
    if changed { note.updated_at = now; }
}

/// 老数据只有内嵌笔记时创建独立笔记供迁移。
fn legacy_merge_note(base: &PaperSnapshot, dup: &PaperSnapshot, now: i64) -> NoteSnapshot {
    NoteSnapshot {
        id: format!("nmerge_{}_{}", base.id.as_str(), dup.id.as_str()),
        paper_id: dup.id.as_str().to_owned(),
        source_library_id: None,
        zotero_key: None,
        title: format!("合并自：{}", dup.title),
        content: dup.notes.clone(),
        format: "markdown".into(),
        source_markdown: None,
        source_html: None,
        source_meta: None,
        assets: None,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    }
}
