//! 文献库治理核心合并与管理操作：查重无损合并、作者规范化、标签管理与相关文献双向互链。

use crate::actions_library::now_millis;
use crate::governance_scan::{scan_author_groups, scan_dedupe_groups};
use crate::state::{AppState, DispatchEffects};
use litboard_core::merge_into_base;
use litboard_model::{
    NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, WorkspaceSnapshot, normalize_paper,
};
use litboard_types::PaperId;
use litboard_ui::BulkEditDraft;

impl AppState {
    /// 扫描并打开库内查重与合并弹窗。
    pub(crate) fn handle_open_dedupe(&mut self) {
        self.view.gov.dedupe_groups = scan_dedupe_groups(self.workspace_ref());
        self.view.gov.dedupe_open = true;
    }

    /// 无损合并单个重复文献组（标签、文件夹、笔记、批注、附件与互链全部并入主条目，重复项软删除）。
    pub(crate) fn handle_merge_dedupe_group(
        &mut self,
        keep_id: &PaperId,
        dup_ids: &[PaperId],
        fx: &mut DispatchEffects,
    ) {
        let Some(mut base) = self.find_paper_clone(keep_id) else { return };
        let now = now_millis();
        let mut merged = 0usize;
        let mut notes_to_upsert: Vec<NoteSnapshot> = Vec::new();
        for dup_id in dup_ids.iter().filter(|id| *id != keep_id) {
            let Some(dup) = self.find_paper_clone(dup_id) else { continue };
            merge_into_base(&mut base, &dup);
            merge_related_and_notes(&mut base, &dup, self.workspace_ref(), &mut notes_to_upsert, now);
            merged += 1;
        }
        if merged == 0 {
            return;
        }
        base.related_ids.retain(|rid| rid != keep_id.as_str() && !dup_ids.iter().any(|d| d.as_str() == rid));
        base.updated_at = now;
        normalize_paper(&mut base);
        self.upsert_paper_quiet(base);
        for note in notes_to_upsert {
            self.upsert_note_quiet(note);
        }
        for dup_id in dup_ids.iter().filter(|id| *id != keep_id) {
            let _ = self.soft_delete_quiet(dup_id, now);
        }
        self.flush_and_rebuild();
        self.view.gov.dedupe_groups = scan_dedupe_groups(self.workspace_ref());
        fx.toast = Some(format!("已无损合并 {merged} 篇重复文献至主条目"));
    }

    /// 一键合并当前查重列表中的全部重复组。
    pub(crate) fn handle_merge_all_dedupe(&mut self, fx: &mut DispatchEffects) {
        let plan: Vec<(PaperId, Vec<PaperId>)> = self.view.gov.dedupe_groups.iter().map(|g| {
            let dups = g.items.iter().filter(|i| i.id != g.keep_id).map(|i| i.id.clone()).collect();
            (g.keep_id.clone(), dups)
        }).collect();
        for (keep_id, dup_ids) in plan {
            self.handle_merge_dedupe_group(&keep_id, &dup_ids, fx);
        }
        fx.toast = Some("已合并全部疑似重复文献组".into());
    }

    /// 批量将多个作者变体统一替换为规范作者名并落盘。
    pub(crate) fn handle_merge_authors(&mut self, variants: &[String], canonical: &str, fx: &mut DispatchEffects) {
        let target = canonical.trim();
        if target.is_empty() || variants.is_empty() {
            self.push_issue("warn", "作者合并参数为空，已跳过");
            return;
        }
        let now = now_millis();
        let active: Vec<PaperSnapshot> = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).cloned().collect();
        let mut updated = 0usize;
        for mut p in active {
            let mut changed = false;
            let mut next_authors = Vec::with_capacity(p.authors.len());
            for a in &p.authors {
                let rep = if variants.iter().any(|v| v == a) { changed = true; target } else { a.as_str() };
                if !next_authors.iter().any(|x: &String| x == rep) {
                    next_authors.push(rep.to_owned());
                }
            }
            if changed {
                p.authors = next_authors;
                p.creators.clear();
                p.updated_at = now;
                normalize_paper(&mut p);
                self.upsert_paper_quiet(p);
                updated += 1;
            }
        }
        self.flush_and_rebuild();
        self.view.gov.author_groups = scan_author_groups(self.workspace_ref());
        fx.toast = Some(format!("作者规范化完成：已更新 {updated} 篇文献"));
    }

    /// 重命名全库指定标签并迁移颜色记录至 SQLite。
    pub(crate) fn handle_rename_tag(&mut self, from: &str, to: &str, fx: &mut DispatchEffects) {
        let (src, dst) = (from.trim(), to.trim());
        if src.is_empty() || dst.is_empty() || src == dst {
            return;
        }
        let old_color = self.workspace_ref().tag_colors.get(src).cloned();
        let updated = self.rewrite_tags_in_papers(&[src.to_owned()], Some(dst));
        let now = now_millis();
        if let Some(color) = old_color {
            self.set_tag_color_quiet(TagColorRecordSnapshot { tag: dst.to_owned(), color, updated_at: now, deleted_at: None });
            self.set_tag_color_quiet(TagColorRecordSnapshot { tag: src.to_owned(), color: String::new(), updated_at: now, deleted_at: Some(now) });
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("已将标签「{src}」重命名为「{dst}」（{updated} 篇）"));
    }

    /// 将多个源标签合并为一个目标标签并持久化。
    pub(crate) fn handle_merge_tags(&mut self, sources: &[String], target: &str, fx: &mut DispatchEffects) {
        let dst = target.trim();
        if sources.is_empty() || dst.is_empty() {
            return;
        }
        let updated = self.rewrite_tags_in_papers(sources, Some(dst));
        self.flush_and_rebuild();
        fx.toast = Some(format!("已合并 {} 个标签至「{dst}」（{updated} 篇）", sources.len()));
    }

    /// 修改指定标签颜色并持久化到 SQLite `tag_color_records`。
    pub(crate) fn handle_set_tag_color(&mut self, tag: &str, color_hex: u32, fx: &mut DispatchEffects) {
        let clean = tag.trim();
        if clean.is_empty() {
            return;
        }
        let rec = TagColorRecordSnapshot {
            tag: clean.to_owned(),
            color: format!("#{color_hex:06x}"),
            updated_at: now_millis(),
            deleted_at: None,
        };
        self.set_tag_color_quiet(rec);
        self.flush_and_rebuild();
        fx.toast = Some(format!("已更新标签「{clean}」配色"));
    }

    /// 从全库文献中删除指定标签并墓碑化其颜色记录。
    pub(crate) fn handle_delete_tag(&mut self, tag: &str, fx: &mut DispatchEffects) {
        let clean = tag.trim();
        if clean.is_empty() {
            return;
        }
        let updated = self.rewrite_tags_in_papers(&[clean.to_owned()], None);
        let now = now_millis();
        self.set_tag_color_quiet(TagColorRecordSnapshot { tag: clean.to_owned(), color: String::new(), updated_at: now, deleted_at: Some(now) });
        if self.view.selected_tag.as_deref() == Some(clean) {
            self.view.selected_tag = None;
        }
        self.flush_and_rebuild();
        fx.toast = Some(format!("已删除标签「{clean}」（影响 {updated} 篇）"));
    }

    /// 添加或解除两篇文献之间的双向 `related_ids` 互链并落盘。
    pub(crate) fn handle_link_related(&mut self, a: &PaperId, b: &PaperId, link: bool, fx: &mut DispatchEffects) {
        if a == b {
            return;
        }
        let (Some(mut pa), Some(mut pb)) = (self.find_paper_clone(a), self.find_paper_clone(b)) else { return };
        let now = now_millis();
        if link {
            if !pa.related_ids.iter().any(|x| x == b.as_str()) { pa.related_ids.push(b.as_str().to_owned()); }
            if !pb.related_ids.iter().any(|x| x == a.as_str()) { pb.related_ids.push(a.as_str().to_owned()); }
        } else {
            pa.related_ids.retain(|x| x != b.as_str());
            pb.related_ids.retain(|x| x != a.as_str());
        }
        pa.updated_at = now;
        pb.updated_at = now;
        self.upsert_paper_quiet(pa);
        self.upsert_paper_quiet(pb);
        self.flush_and_rebuild();
        fx.toast = Some(if link { "已建立相关文献双向互链" } else { "已解除相关文献互链" }.into());
    }

    /// 批量替换或删除全库活跃文献中的指定标签并返回受影响篇数。
    fn rewrite_tags_in_papers(&mut self, sources: &[String], replacement: Option<&str>) -> usize {
        let now = now_millis();
        let papers: Vec<PaperSnapshot> = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()).cloned().collect();
        let mut updated = 0usize;
        for mut p in papers {
            if !p.tags.iter().any(|t| sources.iter().any(|s| s == t)) {
                continue;
            }
            let mut next = Vec::with_capacity(p.tags.len());
            for t in &p.tags {
                if sources.iter().any(|s| s == t) {
                    if let Some(dst) = replacement && !next.iter().any(|x: &String| x == dst) {
                        next.push(dst.to_owned());
                    }
                } else if !next.iter().any(|x: &String| x == t) {
                    next.push(t.clone());
                }
            }
            p.tags = next;
            p.updated_at = now;
            normalize_paper(&mut p);
            self.upsert_paper_quiet(p);
            updated += 1;
        }
        updated
    }
}

/// 将重复项的互链、独立笔记与遗留笔记文本无损并入主条目。
fn merge_related_and_notes(
    base: &mut PaperSnapshot,
    dup: &PaperSnapshot,
    ws: &WorkspaceSnapshot,
    notes_out: &mut Vec<NoteSnapshot>,
    now: i64,
) {
    for rid in &dup.related_ids {
        if rid != base.id.as_str() && !base.related_ids.iter().any(|x| x == rid) {
            base.related_ids.push(rid.clone());
        }
    }
    let mut reparented = false;
    for note in ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == dup.id.as_str()) {
        let mut moved = note.clone();
        moved.paper_id = base.id.as_str().to_owned();
        moved.updated_at = now;
        notes_out.push(moved);
        reparented = true;
    }
    if !reparented && !dup.notes.trim().is_empty() && !base.notes.contains(dup.notes.trim()) {
        notes_out.push(NoteSnapshot {
            id: format!("nmerge_{}_{}", base.id.as_str(), dup.id.as_str()),
            paper_id: base.id.as_str().to_owned(),
            source_library_id: None, zotero_key: None,
            title: format!("合并自：{}", dup.title), content: dup.notes.clone(),
            format: "markdown".into(), source_markdown: None, source_html: None,
            source_meta: None, assets: None, created_at: now, updated_at: now, deleted_at: None,
        });
    }
}

/// 将单次批量编辑草稿字段应用到单篇文献并归一化。
pub(crate) fn apply_bulk_draft_to_paper(
    p: &mut PaperSnapshot,
    draft: &BulkEditDraft,
    parsed_year: Option<i64>,
    add_tags: &[String],
    remove_tags: &[String],
    now: i64,
) {
    if !draft.status.is_empty() { p.status = draft.status.clone(); }
    if draft.clear_year { p.year = None; p.date.clear(); } else if let Some(y) = parsed_year { p.year = Some(y); p.date = y.to_string(); }
    if draft.clear_venue { p.venue.clear(); } else if !draft.venue.trim().is_empty() { p.venue = draft.venue.trim().to_owned(); }
    if let Some(r) = draft.rating { p.rating = i64::from(r.min(5)); }
    for t in add_tags { if !p.tags.iter().any(|x| x == t) { p.tags.push(t.clone()); } }
    if !remove_tags.is_empty() { p.tags.retain(|t| !remove_tags.iter().any(|r| r == t)); }
    p.updated_at = now;
    normalize_paper(p);
}

/// 按逗号或分号拆分非空标签词元。
pub(crate) fn parse_csv_tokens(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}
