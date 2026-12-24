//! 文献库治理核心合并与管理操作：查重无损合并、作者规范化、标签管理与相关文献双向互链。

use crate::actions_library::now_millis;
use crate::governance_scan::{scan_author_groups, scan_dedupe_groups};
use crate::state::{AppState, DispatchEffects};
use litboard_core::dedupe::merge_into_base_with_aliases;
use litboard_model::{
    PaperSnapshot, TagColorRecordSnapshot, WorkspaceSnapshot, normalize_paper,
};
use litboard_types::PaperId;
#[path = "governance_merge_notes.rs"]
mod notes;
use notes::merge_related_and_notes;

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
        if !self.merge_dedupe_group_quiet(keep_id, dup_ids) {
            fx.toast = Some("查重分组已变化，请重新扫描".into());
            return;
        }
        if !self.commit_governance(fx) { return; }
        self.view.gov.dedupe_groups = scan_dedupe_groups(self.workspace_ref());
        fx.toast = Some(format!("已无损合并 {} 篇重复文献至主条目", dup_ids.len()));
    }

    /// 合并一个分组的实体，由外层动作统一提交。
    fn merge_dedupe_group_quiet(&mut self, keep_id: &PaperId, dup_ids: &[PaperId]) -> bool {
        if !valid_dedupe_group(self.workspace_ref(), keep_id, dup_ids) { return false; }
        let Some(mut base) = self.find_paper_clone(keep_id) else { return false };
        let now = now_millis();
        let mut merged_notes = self.workspace_ref().notes.clone();
        for dup_id in dup_ids {
            let Some(dup) = self.find_paper_clone(dup_id) else { continue };
            let aliases = merge_into_base_with_aliases(&mut base, &dup);
            merge_related_and_notes(&mut base, &dup, &mut merged_notes, &aliases, now);
        }
        let notes_to_upsert: Vec<_> = merged_notes.into_iter().enumerate()
            .filter_map(|(i, note)| (self.workspace_ref().notes.get(i) != Some(&note)).then_some(note)).collect();
        base.related_ids.retain(|rid| rid != keep_id.as_str() && !dup_ids.iter().any(|d| d.as_str() == rid));
        base.updated_at = now;
        normalize_paper(&mut base);
        self.upsert_paper_quiet(base);
        self.redirect_duplicate_links(keep_id, dup_ids, now);
        for note in notes_to_upsert { self.upsert_note_quiet(note); }
        for dup_id in dup_ids { let _ = self.soft_delete_quiet(dup_id, now); }
        true
    }

    /// 一键合并当前查重列表中的全部重复组。
    pub(crate) fn handle_merge_all_dedupe(&mut self, fx: &mut DispatchEffects) {
        let plan: Vec<(PaperId, Vec<PaperId>)> = self.view.gov.dedupe_groups.iter().map(|g| {
            let dups = g.items.iter().filter(|i| i.id != g.keep_id).map(|i| i.id.clone()).collect();
            (g.keep_id.clone(), dups)
        }).collect();
        if plan.iter().any(|(keep, dups)| !valid_dedupe_group(self.workspace_ref(), keep, dups)) {
            fx.toast = Some("查重分组已变化，请重新扫描".into());
            return;
        }
        for (keep_id, dup_ids) in plan { self.merge_dedupe_group_quiet(&keep_id, &dup_ids); }
        if !self.commit_governance(fx) { return; }
        self.view.gov.dedupe_groups = scan_dedupe_groups(self.workspace_ref());
        fx.toast = Some("已合并全部疑似重复文献组".into());
    }

    /// 将其他文献的关联目标重定向至保留条目，避免指向回收站。
    fn redirect_duplicate_links(&mut self, keep_id: &PaperId, dup_ids: &[PaperId], now: i64) {
        let affected: Vec<_> = self.workspace_ref().papers.iter()
            .filter(|p| p.id != *keep_id && !dup_ids.contains(&p.id))
            .filter(|p| p.related_ids.iter().any(|r| dup_ids.iter().any(|d| d.as_str() == r)))
            .cloned().collect();
        for mut p in affected {
            for id in &mut p.related_ids {
                if dup_ids.iter().any(|d| d.as_str() == id) { *id = keep_id.as_str().to_owned(); }
            }
            let mut seen = std::collections::HashSet::new();
            p.related_ids.retain(|id| id != p.id.as_str() && seen.insert(id.clone()));
            p.updated_at = now;
            self.upsert_paper_quiet(p);
        }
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
            if replace_author_names(&mut p, variants, target) {
                p.updated_at = now;
                normalize_paper(&mut p);
                self.upsert_paper_quiet(p);
                updated += 1;
            }
        }
        if !self.commit_governance(fx) { return; }
        self.view.gov.author_groups = scan_author_groups(self.workspace_ref());
        fx.toast = Some(format!("作者规范化完成：已更新 {updated} 篇文献"));
    }

    /// 重命名全库指定标签并迁移颜色记录至 SQLite。
    pub(crate) fn handle_rename_tag(&mut self, from: &str, to: &str, fx: &mut DispatchEffects) {
        let (src, dst) = (from.trim(), to.trim());
        if src.is_empty() || dst.is_empty() || src == dst {
            return;
        }
        let updated = self.rewrite_tags_in_papers(&[src.to_owned()], Some(dst));
        self.migrate_tag_color(src, dst, now_millis());
        if self.view.selected_tag.as_deref() == Some(src) { self.view.selected_tag = Some(dst.to_owned()); }
        if !self.commit_governance(fx) { return; }
        fx.toast = Some(format!("已将标签「{src}」重命名为「{dst}」（{updated} 篇）"));
    }

    /// 将多个源标签合并为一个目标标签并持久化。
    pub(crate) fn handle_merge_tags(&mut self, sources: &[String], target: &str, fx: &mut DispatchEffects) {
        let dst = target.trim();
        if sources.is_empty() || dst.is_empty() {
            return;
        }
        let updated = self.rewrite_tags_in_papers(sources, Some(dst));
        let now = now_millis();
        for source in sources.iter().filter(|source| source.as_str() != dst) {
            self.migrate_tag_color(source, dst, now);
        }
        if self.view.selected_tag.as_ref().is_some_and(|t| sources.contains(t)) { self.view.selected_tag = Some(dst.to_owned()); }
        if !self.commit_governance(fx) { return; }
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
        if !self.commit_governance(fx) { return; }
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
        if !self.commit_governance(fx) { return; }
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
        if !self.commit_governance(fx) { return; }
        fx.toast = Some(if link { "已建立相关文献双向互链" } else { "已解除相关文献互链" }.into());
    }

    /// 按源标签顺序迁移颜色并写入来源墓碑。
    fn migrate_tag_color(&mut self, src: &str, dst: &str, now: i64) {
        if let Some(color) = self.workspace_ref().tag_colors.get(src).cloned() {
            self.set_tag_color_quiet(TagColorRecordSnapshot { tag: dst.to_owned(), color, updated_at: now, deleted_at: None });
            self.set_tag_color_quiet(TagColorRecordSnapshot { tag: src.to_owned(), color: String::new(), updated_at: now, deleted_at: Some(now) });
        }
    }

    /// 批量替换或删除标签，包含回收站文献。
    fn rewrite_tags_in_papers(&mut self, sources: &[String], replacement: Option<&str>) -> usize {
        let now = now_millis();
        let papers: Vec<PaperSnapshot> = self.workspace_ref().papers.iter()
            .filter(|p| p.tags.iter().any(|t| sources.contains(t))).cloned().collect();
        let updated = papers.len();
        for mut p in papers {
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
        }
        updated
    }
}

/// 更新作者变体，保留编辑者等其他创作者角色。
fn replace_author_names(p: &mut PaperSnapshot, variants: &[String], target: &str) -> bool {
    if !p.authors.iter().any(|a| variants.contains(a)) { return false; }
    let mut seen = std::collections::HashSet::new();
    p.authors = p.authors.iter().map(|a| if variants.contains(a) { target.to_owned() } else { a.clone() })
        .filter(|a| seen.insert(a.clone())).collect();
    p.creators.retain(|c| c.creator_type != "author");
    p.creators.extend(p.authors.iter().filter_map(|a| litboard_model::parse_creator_name(a)));
    true
}

/// 重新验证用户选中的主条目和重复项仍在同一身份分组。
fn valid_dedupe_group(ws: &WorkspaceSnapshot, keep_id: &PaperId, dup_ids: &[PaperId]) -> bool {
    !dup_ids.is_empty() && !dup_ids.contains(keep_id)
        && dup_ids.iter().collect::<std::collections::HashSet<_>>().len() == dup_ids.len()
        && scan_dedupe_groups(ws).iter().any(|group| {
            group.items.iter().any(|p| p.id == *keep_id)
                && dup_ids.iter().all(|id| group.items.iter().any(|p| p.id == *id))
        })
}

/// 应用批量字段改动并归一化文献。
pub(crate) fn apply_bulk_draft_to_paper(paper: &mut PaperSnapshot, fields: &litboard_ui::PaperFieldEdits) {
    crate::governance_ops::apply_fields(paper, fields);
}

/// 按逗号或分号拆分非空标签词元。
pub(crate) fn parse_csv_tokens(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}
