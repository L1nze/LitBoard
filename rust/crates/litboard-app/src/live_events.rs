//! 后台集成事件消费：处理浏览器扩展入库、批量补全增量落盘、OA PDF 挂接与 GitHub Release 更新回显。

use crate::actions_library::now_millis;
use crate::live_bridge::{BridgeEvent, apply_pdf_to_paper};
use crate::live_enrich::{EnrichEvent, EnrichedMetadata, merge_enriched_into_paper};
use crate::live_oa_pdf::DownloadedPdf;
use crate::state::AppState;
use litboard_model::normalize_paper;
use litboard_platform::UpdateStatus;

impl AppState {
    /// 轮询浏览器扩展桥、后台批量补全与在线更新通道，持久化变更并返回待弹 Toast。
    pub fn poll_background_integrations(&mut self) -> Vec<String> {
        let mut toasts = Vec::new();
        for ev in self.integrations.bridge.drain_events() {
            self.apply_bridge_event(ev, &mut toasts);
        }
        for ev in self.integrations.enrich.drain_events() {
            self.apply_enrich_event(ev, &mut toasts);
        }
        for st in self.integrations.updater.drain_statuses() {
            self.apply_update_status(st, &mut toasts);
        }
        self.view.integrations.bridge = self.integrations.bridge.to_view_state();
        toasts
    }

    /// 消费单条浏览器扩展事件并增量持久化至 SQLite。
    fn apply_bridge_event(&mut self, ev: BridgeEvent, toasts: &mut Vec<String>) {
        match ev {
            BridgeEvent::SavePaper(paper) => {
                let title = paper.title.clone();
                self.upsert_paper_and_persist(*paper);
                toasts.push(format!("浏览器扩展已入库：{title}"));
            }
            BridgeEvent::AssignFolder(id, folder) => {
                let mut effects = crate::state::DispatchEffects::default();
                self.handle_assign_folder(&id, folder, &mut effects);
                toasts.extend(effects.toast);
            }
            BridgeEvent::AttachPdf { paper_id, file_name, path } => {
                if let Some(mut paper) =
                    self.workspace_ref().papers.iter().find(|p| p.id.as_str() == paper_id).cloned()
                {
                    apply_pdf_to_paper(&mut paper, &file_name, &path);
                    self.upsert_paper_and_persist(paper);
                    toasts.push(format!("浏览器扩展已挂载 PDF：{file_name}"));
                }
            }
        }
    }

    /// 消费单条后台元数据检索、批量补全或 OA PDF 下载事件。
    fn apply_enrich_event(&mut self, ev: EnrichEvent, toasts: &mut Vec<String>) {
        match ev {
            EnrichEvent::SingleLookup(Ok(m)) => self.apply_single_lookup_ok(m, toasts),
            EnrichEvent::SingleLookup(Err(err)) => {
                self.view.integrations.enrich.add_lookup_busy = false;
                self.view.integrations.enrich.add_lookup_status = err.clone();
                toasts.push(err);
            }
            EnrichEvent::PaperPatched { paper_id, meta, journal_rank, done, total, updated } => {
                self.apply_paper_patch(&paper_id, &meta, journal_rank.map(|r| *r));
                self.update_enrich_progress(done, total, updated);
            }
            EnrichEvent::Progress { done, total, updated } => {
                self.update_enrich_progress(done, total, updated);
            }
            EnrichEvent::BatchFinished { done, total, updated, cancelled } => {
                self.finish_batch_enrich(done, total, updated, cancelled, toasts);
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
        self.view.integrations.update_checking = matches!(status, UpdateStatus::Checking);
        self.update_status = status.clone();
        match status {
            UpdateStatus::UpToDate { current_version } => {
                self.view.integrations.update_release_url = None;
                self.view.integrations.update_available_version = None;
                self.view.integrations.update_release_notes.clear();
                self.view.update_status_text = format!("已是最新 ({current_version})");
                if !silent { toasts.push(self.view.update_status_text.clone()); }
            }
            UpdateStatus::Available { version, release_url } => {
                let skipped = silent && self.settings.ignored_update_version == version;
                self.view.integrations.update_release_url = Some(release_url);
                self.view.integrations.update_available_version = Some(version.clone());
                self.view.integrations.update_release_notes = self.integrations.updater.latest_notes.clone();
                self.view.integrations.update_banner_dismissed = skipped;
                self.view.update_status_text = format!("发现新版 {version}");
                if !skipped { toasts.push(format!("发现新版本 {version}，点击顶部更新横幅即可下载安装")); }
            }
            UpdateStatus::Error(err) => {
                self.view.integrations.update_release_url = None;
                if !silent {
                    self.view.update_status_text = format!("检查失败：{err}");
                    toasts.push(self.view.update_status_text.clone());
                }
            }
            UpdateStatus::Checking => { self.view.update_status_text = "正在检查更新…".into(); }
            UpdateStatus::Idle => { self.view.update_status_text = format!("v{}", crate::live_update::APP_CURRENT_VERSION); }
        }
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
                if let Some(mut p) = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == paper_id).cloned() {
                    let path_str = pdf.path.to_string_lossy().into_owned();
                    apply_pdf_to_paper(&mut p, &pdf.file_name, &path_str);
                    self.upsert_paper_and_persist(p);
                    toasts.push(format!("已下载并挂载 OA PDF：{}（{} KB）", pdf.file_name, pdf.bytes_len.div_ceil(1024)));
                }
            }
            Err(err) => toasts.push(format!("获取 PDF 失败：{err}")),
        }
    }

    /// 将单篇在线检索结果回填到「添加文献」表单草稿。
    fn apply_single_lookup_ok(&mut self, m: EnrichedMetadata, toasts: &mut Vec<String>) {
        self.view.integrations.enrich.add_lookup_busy = false;
        self.view.integrations.enrich.add_lookup_status = format!("已从 {} 自动回填元数据", m.source);
        if !m.title.is_empty() { self.view.add_draft.title = m.title; }
        if !m.authors.is_empty() { self.view.add_draft.authors = m.authors.join("; "); }
        if let Some(y) = m.year { self.view.add_draft.year = y.to_string(); }
        if !m.venue.is_empty() { self.view.add_draft.venue = m.venue; }
        if !m.doi.is_empty() { self.view.add_draft.doi = m.doi; }
        if !m.abstract_text.is_empty() { self.view.integrations.enrich.add_abstract = m.abstract_text; }
        toasts.push("在线元数据检索成功并已回填表单".into());
    }

    /// 将批量补全单篇命中补丁增量合并并立即持久化。
    fn apply_paper_patch(
        &mut self,
        paper_id: &str,
        meta: &EnrichedMetadata,
        journal_rank: Option<litboard_model::JournalRankSnapshot>,
    ) {
        self.integrations.enrich.mark_attempted(paper_id);
        let Some(mut p) = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == paper_id).cloned() else { return };
        let mut changed = merge_enriched_into_paper(&mut p, meta);
        if let Some(rank) = journal_rank {
            p.journal_rank = Some(rank);
            p.journal_rank_checked_at = Some(now_millis());
            changed = true;
        }
        if changed {
            p.updated_at = now_millis();
            normalize_paper(&mut p);
            self.upsert_paper_and_persist(p);
        }
    }

    fn update_enrich_progress(&mut self, done: usize, total: usize, updated: usize) {
        self.view.integrations.enrich.done = done;
        self.view.integrations.enrich.total = total;
        self.view.integrations.enrich.updated = updated;
    }

    fn finish_batch_enrich(&mut self, done: usize, total: usize, updated: usize, cancelled: bool, toasts: &mut Vec<String>) {
        self.view.integrations.enrich.running = false;
        self.update_enrich_progress(done, total, updated);
        if !cancelled { self.integrations.enrich.reset_checkpoint(); }
        let msg = if cancelled {
            format!("已中断批量补全（已完成 {done}/{total}，保留 {updated} 篇结果，下次将断点续跑）")
        } else {
            format!("批量元数据补全完成：处理 {done}/{total} 篇，更新 {updated} 篇")
        };
        self.view.integrations.enrich.status_text = msg.clone();
        toasts.push(msg);
    }
}
