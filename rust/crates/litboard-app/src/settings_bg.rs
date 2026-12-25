//! 非阻塞后台同步与探测调度器（`mpsc` + `SharedWaker` + `CancelToken` + 15 分钟自动同步）。

use crate::runner::SharedWaker;
#[path = "settings_bg_probes.rs"]
mod settings_bg_probes;
use crate::settings_sync_dispatch::Revision;
use crate::settings_probes::BackfillReport;
use crate::settings_webdav::{populate_mirror_dialog, populate_plan_dialog};
use crate::state::{AppState, DispatchEffects};
use litboard_net::CancelToken;
use litboard_sync::{CloudMirrorPlan, FullSyncCommitResult, MirrorApplyResult, SyncPlan};
use litboard_ui::SyncDialogMode;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// 默认自动同步核对间隔（15 分钟，严格对齐 Electron 发布版）。
pub const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// 「立即同步」后台执行结果。
pub enum RunSyncOutcome {
    /// 无冲突并已自动写回远端（含附件与加密配置同步结果）。
    Applied(Box<FullSyncCommitResult>),
    /// 存在冲突或批量删除保护，需弹出对照窗口。
    NeedsResolution(Box<SyncPlan>),
}

/// 后台网络与同步线程回传主线程的完成消息。
pub enum BgJobResult {
    /// 自动 BibTeX 同步完成。
    BibSynced(u64, Result<String, String>),
    /// 批量导出主 PDF 结束。
    PdfExported(String),
    #[doc = "多源检索结束。"] Discovery(Result<Box<litboard_research::discovery_live::Screened>, String>, Option<i32>, Option<i32>, bool),
    #[doc = "WebDAV 登录测试完成。"] WebDavTest(Result<String, String>),
    #[doc = "只读查看云端完成。"] RemoteInspect(Result<String, String>),
    #[doc = "立即同步完成。"] RunSyncDone { #[doc = "是否静默自动同步。"] silent: bool, #[doc = "执行结果。"] result: Result<RunSyncOutcome, String> },
    #[doc = "远端同步/恢复对照计划已生成。"] SyncPlanReady { #[doc = "对照弹窗模式。"] mode: SyncDialogMode, #[doc = "计划结果。"] result: Result<Box<SyncPlan>, String> },
    #[doc = "云端整理计划已生成。"] MirrorPlanReady(Result<Box<CloudMirrorPlan>, String>),
    #[doc = "对照决议应用完成。"] ApplySyncDone(Result<Box<FullSyncCommitResult>, String>),
    #[doc = "云端整理执行完成。"] ApplyMirrorDone(Result<Box<MirrorApplyResult>, String>),
    #[doc = "划词翻译真实探测完成。"] TranslatorTest(Result<String, String>),
    #[doc = "期刊分区真实探测完成。"] JournalRankTest(Result<String, String>),
    #[doc = "科研检索服务真实探测完成。"] ResearchSourcesTest(Result<String, String>),
    #[doc = "调研库批量摘要回填完成。"] AbstractBackfillDone(Result<BackfillReport, String>),
    #[doc = "设置中心拉取 AI 模型列表完成。"] AiModelsFetched { #[doc = "服务商下标。"] provider_idx: usize, #[doc = "拉取结果。"] result: Result<Vec<String>, String> },
    #[doc = "设置中心测试 AI 模型完成。"] AiProviderTested(Result<String, String>),
    #[doc = "后台全文索引进度。"] FulltextProgress(crate::fulltext_bg::FulltextProgress),
    #[doc = "后台全文索引完成或取消。"] FulltextDone(crate::fulltext_bg::FulltextBuildSummary),
    #[doc = "更新包校验及暂存结果。"] UpdateDownloaded(Result<crate::live_update::Receipt, String>),
    #[doc = "后台复核完成，持有文件直到主线程启动或定位。"] InstallerFinished(Result<std::fs::File, String>),
    #[doc = "阅读器后台划词翻译完成。"] ReaderTranslateDone {
        #[doc = "目标阅读标签 ID。"] tab_id: String,
        #[doc = "冻结请求身份、来源及语言。"] request: litboard_ui::reader_types::ReaderTranslationRequest,
        #[doc = "翻译服务商显示名。"] provider_label: String,
        #[doc = "译文及状态或错误信息。"] result: Result<(String, String), String>,
    },
}

/// 后台任务通道、取消令牌、唤醒器与 15 分钟自动同步计时器。
pub struct BgRuntime {
    pub(crate) sync_revision: Option<Revision>,
    pub(crate) sync_cancel: Option<CancelToken>,
    pub(crate) sync_stale: Option<CancelToken>,
    pub(crate) plan_revision: Option<Revision>,
    pub(crate) sync_target: Option<String>,
    pub(crate) webdav_read_busy: bool,
    pub(crate) sync_resume: Option<(String, u64, bool, bool)>,
    pub(crate) sync_edit: Option<(String, Instant, bool, bool)>,
    pub(crate) sync_observed_commit: Option<u64>,
    pub(crate) sync_start_commit: Option<u64>,
    pub(crate) sync_manual: bool,
    pub(crate) sync_retry: bool,
    pub(crate) sync_deferred_update: Option<crate::settings_webdav::deferred::DeferredMap>,
    pub(crate) fulltext_busy: bool,
    pub(crate) discovery_cancel: Option<CancelToken>,
    pub(crate) fulltext_cancel: Option<CancelToken>,
    tx: Sender<BgJobResult>,
    rx: Receiver<BgJobResult>,
    /// CPUI 唤醒槽（后台完成后立即唤醒空闲窗口）。
    pub waker: Option<SharedWaker>,
    /// 当前运行中任务的取消令牌。
    pub active_cancel: Option<CancelToken>,
    /// 当前在途后台任务数量。
    pub in_flight: usize,
    /// 上次自动同步核对时刻。
    pub last_auto_sync: Instant,
    /// 自动同步间隔（默认 15 分钟，测试可调短）。
    pub auto_sync_interval: Duration,
}

impl BgRuntime {
    /// 创建后台调度运行时。
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            sync_revision: None, sync_cancel: None, sync_stale: None, plan_revision: None,
            sync_target: None, sync_resume: None, webdav_read_busy: false,
            sync_edit: None, sync_observed_commit: Some(0), sync_start_commit: None,
            sync_manual: false, sync_retry: false, sync_deferred_update: None,
            fulltext_busy: false, fulltext_cancel: None, discovery_cancel: None,
            tx, rx, waker: None, active_cancel: None, in_flight: 0,
            last_auto_sync: Instant::now(), auto_sync_interval: AUTO_SYNC_INTERVAL,
        }
    }

    /// 分配独立取消令牌并唤醒主线程。
    pub fn spawn(&mut self, task: impl FnOnce(CancelToken) -> BgJobResult + Send + 'static) {
        let token = CancelToken::new();
        if self.sync_revision.is_some() && self.sync_cancel.is_none() { self.sync_cancel = Some(token.clone()); }
        self.active_cancel = Some(token.clone());
        self.in_flight += 1;
        let (tx, waker) = (self.tx.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let _ = tx.send(task(token));
            crate::agent_commands::wake_cpui(&waker);
        });
    }

    /// 启动独立取消的后台全文索引线程。
    pub(crate) fn spawn_fulltext(
        &mut self, task: impl FnOnce(CancelToken, Sender<BgJobResult>, Option<SharedWaker>) -> BgJobResult + Send + 'static,
    ) {
        let token = CancelToken::new();
        self.fulltext_cancel = Some(token.clone());
        self.in_flight += 1;
        let (tx, waker) = (self.tx.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let res = task(token, tx.clone(), waker.clone());
            let _ = tx.send(res);
            crate::agent_commands::wake_cpui(&waker);
        });
    }

    /// 取消进行中的后台全文索引构建。
    pub(crate) fn cancel_fulltext(&self) -> bool {
        self.fulltext_cancel.as_ref().is_some_and(|tok| { tok.cancel(); true })
    }

    /// 主动取消当前进行中的后台任务。
    pub fn cancel_active(&mut self) -> bool {
        if let Some(tok) = self.sync_cancel.as_ref().or(self.active_cancel.as_ref()) {
            tok.cancel();
            return true;
        }
        false
    }

    /// 非阻塞取出后台消息。
    pub fn try_recv(&mut self) -> Option<BgJobResult> {
        let item = self.rx.try_recv().ok()?;
        if matches!(item, BgJobResult::FulltextProgress(_)) { return Some(item); }
        self.in_flight = self.in_flight.saturating_sub(1);
        if self.in_flight == 0 { self.active_cancel = None; }
        Some(item)
    }
}

impl Default for BgRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// 绑定 CPUI 唤醒器以便后台同步/探测完成后立即刷新界面。
    pub fn set_settings_waker(&mut self, slot: SharedWaker) {
        self.settings_rt.bg.waker = Some(slot);
    }

    /// 应用后台结果并同步在途阅读器译文。
    pub fn poll_background_jobs(&mut self) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        while let Some(msg) = self.settings_rt.bg.try_recv() {
            self.apply_bg_result(msg, &mut fx);
            self.resume_install_after_sync(&mut fx);
            if fx.should_quit { break; }
            self.invalidate_reader_translations();
        }
        fx
    }
    /// 阻塞等待所有在途后台任务完成（供集成测试验证异步完成态）。
    pub fn wait_for_background_jobs(&mut self, timeout: Duration) -> DispatchEffects {
        let deadline = Instant::now() + timeout;
        let mut last_fx = DispatchEffects::default();
        while self.settings_rt.bg.in_flight > 0 && Instant::now() < deadline {
            let fx = self.poll_background_jobs();
            if fx.toast.is_some() { last_fx = fx; }
            if self.settings_rt.bg.in_flight > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let fx = self.poll_background_jobs();
        if fx.toast.is_some() { last_fx = fx; }
        last_fx
    }

    /// 将单条后台任务结果应用到视图状态与工作区。
    fn apply_bg_result(&mut self, msg: BgJobResult, fx: &mut DispatchEffects) {
        if matches!(msg, BgJobResult::WebDavTest(_) | BgJobResult::RemoteInspect(_)) {
            self.settings_rt.bg.webdav_read_busy = false;
        }
        if !self.accept_sync_result(&msg, fx) { return; }
        match msg {
            BgJobResult::BibSynced(generation, result) => self.finish_auto_bib(generation, result, fx),
            BgJobResult::PdfExported(message) => fx.toast = Some(message),
            BgJobResult::RunSyncDone { silent, result } => self.on_run_sync_done(silent, result, fx),
            BgJobResult::SyncPlanReady { mode, result } => match result {
                Ok(plan) => {
                    populate_plan_dialog(&plan, mode, &mut self.view.sync_dialogs);
                    self.settings_rt.active_sync_plan = Some(*plan);
                    self.hydrate_sync_conflict_meta();
                }
                Err(e) => { self.view.settings.remote_status = format!("生成对照计划失败：{e}"); }
            },
            BgJobResult::MirrorPlanReady(res) => match res {
                Ok(plan) => {
                    populate_mirror_dialog(&plan, &mut self.view.sync_dialogs);
                    self.settings_rt.active_mirror_plan = Some(*plan);
                }
                Err(e) => { self.view.settings.remote_status = format!("生成整理计划失败：{e}"); }
            },
            BgJobResult::ApplySyncDone(res) => self.on_apply_sync_done(res.map(|b| *b), fx),
            BgJobResult::ApplyMirrorDone(res) => self.on_apply_mirror_done(res, fx),
            other => self.apply_probe_bg_result(other, fx),
        }
    }

    /// 处理「立即同步」或 15 分钟自动同步的后台结果。
    fn on_run_sync_done(&mut self, silent: bool, res: Result<RunSyncOutcome, String>, fx: &mut DispatchEffects) {
        self.view.settings.sync_running = false;
        match res {
            Ok(RunSyncOutcome::Applied(applied)) => self.commit_applied_sync(*applied, fx),
            Ok(RunSyncOutcome::NeedsResolution(plan)) => {
                populate_plan_dialog(&plan, SyncDialogMode::Merge, &mut self.view.sync_dialogs);
                self.settings_rt.active_sync_plan = Some(*plan);
                self.hydrate_sync_conflict_meta();
                self.view.settings.remote_status = "检测到同步冲突，请逐项确认".into();
                self.view.sync_status = "云同步待确认冲突".into();
            }
            Err(e) => {
                if self.show_sync_pause(&e, silent, false, fx) { return; }
                let msg = format!("同步失败：{e}");
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = "云同步失败（点击通知查看）".into();
                self.push_issue("error", msg.clone());
                if !silent { fx.toast = Some(msg); }
            }
        }
    }

    /// 显示后台同步决议的提交结果。
    fn on_apply_sync_done(&mut self, res: Result<FullSyncCommitResult, String>, fx: &mut DispatchEffects) {
        self.view.settings.sync_running = false;
        match res {
            Ok(commit) => {
                self.view.sync_dialogs.report_items = self.view.sync_dialogs.conflicts.clone();
                self.view.sync_dialogs.remote_plan_open = false;
                self.settings_rt.active_sync_plan = None;
                self.commit_applied_sync(commit, fx);
            }
            Err(e) => {
                if self.show_sync_pause(&e, false, true, fx) { return; }
                let msg = format!("后台云同步失败：{e}");
                self.view.sync_dialogs.plan_status = msg.clone();
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = "云同步失败".into();
                self.push_issue("error", msg.clone());
                fx.toast = Some(msg);
            }
        }
    }

    /// 处理整理回执并区分部分完成。
    fn on_apply_mirror_done(&mut self, res: Result<Box<MirrorApplyResult>, String>, fx: &mut DispatchEffects) {
        self.view.settings.sync_running = false;
        self.settings_rt.active_mirror_plan = None;
        self.view.sync_dialogs.remote_plan_open = false;
        let res = res.and_then(|mut r| { self.persist_mirror(&mut r)?; Ok(r) });
        self.settings_rt.bg.plan_revision = None;
        let (msg, issue) = match res {
            Ok(r) if r.complete => {
                self.view.sync_dialogs.mirror_missing.clear();
                let msg = if r.moved == 0 { "云端整理完成：归档多余附件 0 项".into() }
                    else { format!("云端整理完成：归档多余附件 {} 项（目录：{}）", r.moved, r.archive_path) };
                (msg, false)
            }
            Ok(r) => {
                self.view.sync_dialogs.mirror_missing.clear();
                let detail = r.archive_error.as_ref().map(ToString::to_string).unwrap_or_default();
                (format!("云端库已核实，归档未完成（已归档 {} 项；{}）：{}，请重新预览", r.moved, r.archive_path, detail), true)
            }
            Err(e) => (format!("云端整理失败：{e}，请重新预览"), true),
        };
        self.view.sync_dialogs.plan_status = msg.clone();
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = msg.clone();
        if issue { self.push_issue("error", msg.clone()); }
        fx.toast = Some(msg);
    }
}
