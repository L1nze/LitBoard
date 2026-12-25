//! 后台集成事件消费：处理浏览器扩展入库、批量补全增量落盘、OA PDF 挂接与 GitHub Release 更新回显。

use crate::actions_library::now_millis;
use crate::live_bridge::{BridgeEvent, apply_pdf_to_paper};
use crate::live_enrich::{EnrichEvent, EnrichedMetadata, merge_bookmark_result, merge_enriched_into_paper};
use crate::live_oa_pdf::DownloadedPdf;
use crate::state::AppState;
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_platform::UpdateStatus;

impl AppState {
    /// 轮询浏览器扩展桥、后台批量补全与在线更新通道，持久化变更并返回待弹 Toast。
    pub fn poll_background_integrations(&mut self) -> Vec<String> {
        let mut toasts = Vec::new();
        for ev in self.integrations.bridge.drain_events() {
            self.apply_bridge_event(ev, &mut toasts);
        }
        let sync_busy = self.settings_rt.bg.sync_revision.is_some() || self.view.sync_dialogs.remote_plan_open;
        if !sync_busy { self.poll_pdf_lookups(&mut toasts); }
        for ev in self.integrations.enrich.drain_ready_events(sync_busy) {
            self.apply_enrich_event(ev, &mut toasts);
        }
        if !sync_busy && self.integrations.enrich.pending_auto_rank_refresh && !self.view.integrations.enrich.running {
            self.maybe_auto_refresh_visible_ranks();
        }
        for st in self.integrations.updater.drain_statuses() {
            self.apply_update_status(st, &mut toasts);
        }
        if self.view.settings.sync_running && let Ok(mut slot) = self.settings_rt.sync_progress.lock()
            && let Some(msg) = slot.take()
        {
            self.view.sync_status = msg.clone();
            self.view.settings.remote_status = msg;
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
        toasts
    }

    /// 消费单条浏览器扩展事件并增量持久化至 SQLite。
    fn apply_bridge_event(&mut self, ev: BridgeEvent, toasts: &mut Vec<String>) {
        match ev {
            BridgeEvent::SavePaper(paper) => {
                let title = paper.title.clone();
                toasts.push(match self.persist_paper(*paper) {
                    Ok(()) => format!("浏览器扩展已入库：{title}"),
                    Err(e) => e,
                });
            }
            BridgeEvent::Supplement { paper_id, request } => {
                if let Err(e) = self.supplement_bookmark(&paper_id, request) { toasts.push(e); }
            }
            BridgeEvent::AssignFolder(id, folder) => {
                let mut effects = crate::state::DispatchEffects::default();
                self.handle_assign_folder(&id, folder, &mut effects);
                toasts.extend(effects.toast);
            }
            BridgeEvent::AttachPdf { paper_id, file_name, path, fingerprint } => {
                let status = self.attach_received_pdf(&paper_id, &file_name, &path, &fingerprint);
                toasts.push(status.unwrap_or_else(|e| e));
            }
        }
    }

    /// 扩展和开放获取下载均在保存成功后索引。
    fn attach_received_pdf(&mut self, id: &str, name: &str, path: &str, hash: &str) -> Result<String, String> {
        let mut paper = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == id
            && p.deleted_at.is_none()).cloned().ok_or("PDF 挂接失败，目标文献不存在")?;
        let Some(att) = apply_pdf_to_paper(&mut paper, name, path, hash) else {
            return Ok(format!("已有相同 PDF：{name}"));
        };
        self.persist_paper(paper)?;
        self.ensure_fulltext_loaded();
        let result = crate::pdf_direct_import::index_attachment_if_missing(
            self.fulltext.as_ref(), id, &att, None, now_millis(),
        );
        if let Err(error) = result { return Ok(format!("已挂载 PDF：{name}，索引失败：{error}")); }
        self.rebuild_projection();
        Ok(format!("已挂载 PDF：{name}"))
    }

    /// 仅提交仍匹配发出时身份和来源的回执。
    fn finish_bookmark(&mut self, baseline: &PaperSnapshot, meta: Option<Box<EnrichedMetadata>>,
        files: Vec<DownloadedPdf>) -> Result<(), String> {
        if self.has_unsaved_library_changes() { return Ok(()); }
        let Some(entry) = self.workspace_ref().papers.iter().find(|p| p.id == baseline.id
            && p.added_at == baseline.added_at && p.doi == baseline.doi && p.deleted_at.is_none()
            && p.source_type == baseline.source_type && p.source_library_id == baseline.source_library_id)
        else { return Ok(()); };
        let attached = entry.attachments.iter().any(|a| a.kind == "pdf" && !a.path.is_empty());
        let editing = self.view.detail_editing && self.view.edit_draft.paper_id.as_ref() == Some(&baseline.id);
        if let Some(mut meta) = meta.filter(|_| !editing) {
            let mut paper = entry.clone();
            if merge_bookmark_result(&mut paper, baseline, &mut meta) {
                paper.updated_at = now_millis();
                normalize_paper(&mut paper);
                self.persist_paper(paper)?;
            }
        }
        if !attached {
            for file in files {
                self.attach_received_pdf(baseline.id.as_str(), &file.file_name, &file.path.to_string_lossy(), &file.fingerprint)?;
            }
        }
        Ok(())
    }

    /// 消费单条后台元数据检索、批量补全或 OA PDF 下载事件。
    fn apply_enrich_event(&mut self, ev: EnrichEvent, toasts: &mut Vec<String>) {
        match ev {
            EnrichEvent::SingleLookup { query, result } => self.finish_single_lookup(&query, result, toasts),
            EnrichEvent::PaperPatched { paper_id, baseline, meta, journal_rank, done, total, .. } => {
                if self.integrations.enrich.batch_cancelled() { return; }
                let rank = journal_rank.map(|(r, t)| (*r, t));
                let updated = self.apply_paper_patch(&paper_id, &baseline, &meta, rank, toasts);
                self.update_enrich_progress(done, total, updated);
            }
            EnrichEvent::Progress { done, total, .. } => self.update_enrich_progress(done, total, false),
            EnrichEvent::BatchFinished { done, total, cancelled, .. } => {
                let cancelled = cancelled || self.integrations.enrich.batch_cancelled();
                let done = if cancelled { self.view.integrations.enrich.done } else { done };
                self.finish_batch_enrich(done, total, cancelled, toasts);
            }
            EnrichEvent::Bookmark { baseline, meta, files } => {
                if let Err(e) = self.finish_bookmark(&baseline, meta, files) { toasts.push(e); }
            }
            EnrichEvent::OaPdfFetched { paper_id, result } => {
                self.apply_oa_pdf_result(&paper_id, result, toasts);
            }
        }
    }

    /// 更新版本检查状态和下载链接。
    fn apply_update_status(&mut self, status: UpdateStatus, toasts: &mut Vec<String>) {
        let silent = self.integrations.updater.silent_check;
        self.integrations.updater.silent_check = false;
        let view = &mut self.view.integrations;
        view.update_checking = matches!(status, UpdateStatus::Checking);
        self.update_status = status.clone();
        match status {
            UpdateStatus::Available { version, release_url } => self.show_update(version, release_url, silent, toasts),
            UpdateStatus::Error(err) if self.integrations.updater.verified.is_some() => {
                let tag = self.integrations.updater.verified.as_ref().unwrap().tag.clone();
                let url = format!("https://github.com/L1nze/LitBoard/releases/tag/{tag}");
                self.show_update(format!("v{}", tag.trim_start_matches('v')), url, silent, toasts);
                if !silent { toasts.push(format!("检查失败：{err}")); }
            }
            UpdateStatus::UpToDate { current_version } => {
                view.update_release_url = None;
                view.update_available_version = None;
                view.update_release_notes.clear();
                view.download_status.clear();
                view.install_ready = false;
                self.view.update_status_text = format!("已是最新 ({current_version})");
                if !silent { toasts.push(self.view.update_status_text.clone()); }
            }
            UpdateStatus::Error(err) if !silent => {
                self.view.update_status_text = format!("检查失败：{err}");
                toasts.push(self.view.update_status_text.clone());
            }
            _ => self.view.update_status_text = format!("v{}", crate::live_update::APP_CURRENT_VERSION),
        }
    }

    /// 恢复就绪状态或后台预下载新版。
    fn show_update(&mut self, version: String, url: String, silent: bool, toasts: &mut Vec<String>) {
        let updater = &self.integrations.updater;
        let view = &mut self.view.integrations;
        let skipped = silent && self.settings.ignored_update_version == version;
        view.update_release_url = Some(url);
        view.update_available_version = Some(version.clone());
        view.update_release_notes = updater.latest_notes.clone();
        view.update_banner_dismissed = skipped;
        view.install_ready = updater.verified.as_ref().is_some_and(|r| r.trusted);
        view.download_status.clear();
        self.view.update_status_text = format!("发现新版 {version}");
        if view.install_ready {
            view.download_status = "更新包已校验就绪".into();
        } else if updater.pending.is_some() && !updater.mocked() && !skipped {
            self.start_update_download(&mut Default::default());
        } else if updater.verified.is_some() {
            view.download_status = "已缓存更新包，请联网重新检查官方摘要".into();
        }
        if !skipped { toasts.push(format!("发现新版本 {version}")); }
    }

    /// 将开放获取 PDF 下载结果挂载为本地附件并增量落盘 SQLite。
    fn apply_oa_pdf_result(
        &mut self,
        paper_id: &str,
        result: Result<DownloadedPdf, String>,
        toasts: &mut Vec<String>,
    ) {
        if self.view.integrations.enrich.pdf_fetching_id.as_deref() == Some(paper_id) {
            self.view.integrations.enrich.pdf_fetching_id = None;
        }
        match result {
            Ok(pdf) => {
                let status = self.attach_received_pdf(paper_id, &pdf.file_name, &pdf.path.to_string_lossy(), &pdf.fingerprint);
                toasts.push(format!("{} · {}", pdf.source, status.unwrap_or_else(|e| e)));
            }
            Err(err) => toasts.push(format!("获取 PDF 失败：{err}")),
        }
    }

    /// 忽略已修改或关闭的添加表单请求。
    fn finish_single_lookup(&mut self, query: &str, result: Result<Box<EnrichedMetadata>,String>, toasts: &mut Vec<String>) {
        self.view.integrations.enrich.add_lookup_busy = false;
        let Some((draft, abstract_text, open, requested)) = self.integrations.enrich.add_lookup_baseline.take() else { return };
        if requested != query || (open && !self.view.add_dialog_open) || self.view.add_draft != draft
            || self.view.integrations.enrich.add_abstract != abstract_text {
            self.view.integrations.enrich.add_lookup_status = litboard_ui::research_view::t(self.view.language,
                "表单已变更，请重新检索", "The form changed. Run the lookup again.").into();
            return;
        }
        match result {
            Ok(m) => self.apply_single_lookup_ok(*m, toasts),
            Err(err) => {
                self.view.integrations.enrich.add_lookup_status = err.clone();
                toasts.push(err);
            }
        }
    }

    /// 将完整在线题录回填可编辑的新增草稿。
    fn apply_single_lookup_ok(&mut self, m: EnrichedMetadata, toasts: &mut Vec<String>) {
        self.view.integrations.enrich.add_lookup_status = if self.view.language == litboard_ui::UiLanguage::EnUs {
            format!("Metadata filled from {}", m.source)
        } else { format!("已从 {} 自动回填元数据", m.source) };
        let draft = &mut self.view.add_draft;
        draft.title = m.title;
        draft.authors = m.authors.join("; ");
        draft.year = m.year.map(|y| y.to_string()).unwrap_or_default();
        draft.venue = m.venue;
        draft.doi = m.doi;
        draft.volume = m.volume;
        draft.issue = m.issue;
        draft.pages = m.pages;
        draft.issn = m.issn;
        draft.isbn = m.isbn;
        draft.publisher = m.publisher;
        draft.url = m.url;
        draft.oa_url = m.oa_url;
        draft.openalex_id = m.openalex_id;
        draft.citations = m.citations.map(|n| n.to_string()).unwrap_or_default();
        draft.citation_source = m.citation_source;
        self.view.integrations.enrich.add_abstract = m.abstract_text;
        toasts.push("在线元数据检索成功并已回填表单".into());
    }

    /// 确认条目仍是请求时的版本后再提交。
    fn apply_paper_patch(
        &mut self, id: &str, baseline: &str, meta: &EnrichedMetadata,
        rank: Option<(litboard_model::JournalRankSnapshot, i64)>, toasts: &mut Vec<String>,
    ) -> bool {
        let Some(p) = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == id) else { return false };
        if p.deleted_at.is_some() || litboard_core::entity_sha1_hash(p) != baseline { return false; }
        if self.has_unsaved_library_changes() || (self.view.detail_editing
            && self.view.edit_draft.paper_id.as_ref().is_some_and(|paper| paper.as_str() == id)) { return false; }
        let mut next = p.clone();
        let changed = merge_enriched_into_paper(&mut next, meta) || rank.is_some();
        if let Some((value, at)) = rank {
            next.journal_rank = Some(value);
            next.journal_rank_checked_at = Some(at);
        }
        if changed {
            next.updated_at = now_millis();
            normalize_paper(&mut next);
            if let Err(err) = self.persist_paper(next.clone()) { toasts.push(err); return false; }
        }
        if !self.view.integrations.enrich.ranks_only
            && let Some(saved) = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == id).cloned()
            && let Err(err) = self.integrations.enrich.mark_attempted(&saved) { toasts.push(err); }
        changed
    }

    /// 只统计实际写入的文献。
    fn update_enrich_progress(&mut self, done: usize, total: usize, saved: bool) {
        let e = &mut self.view.integrations.enrich;
        e.done = done;
        e.total = total;
        e.updated += usize::from(saved);
    }

    /// 分区补查不会清除元数据补全断点。
    fn finish_batch_enrich(&mut self, done: usize, total: usize, cancelled: bool, toasts: &mut Vec<String>) {
        let e = &mut self.view.integrations.enrich;
        e.running = false;
        e.paused = false;
        self.integrations.enrich.finish_batch();
        let task = if e.ranks_only { "期刊分区补查" } else { "批量元数据补全" };
        let status = if cancelled { "已中断" } else { "完成" };
        e.status_text = format!("{task}{status}：处理 {done}/{total} 篇，更新 {} 篇", e.updated);
        toasts.push(e.status_text.clone());
    }
}
