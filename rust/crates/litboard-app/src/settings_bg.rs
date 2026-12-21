//! 非阻塞后台同步与探测调度器（`mpsc` + `SharedWaker` + `CancelToken` + 15 分钟自动同步）。

use crate::runner::SharedWaker;
use crate::settings_ops::research_stats_op;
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
    /// WebDAV 登录测试完成。
    WebDavTest(Result<String, String>),
    /// 只读查看云端完成。
    RemoteInspect(Result<String, String>),
    /// 立即同步完成。
    RunSyncDone {
        /// 是否为 15 分钟静默自动同步。
        silent: bool,
        /// 执行结果。
        result: Result<RunSyncOutcome, String>,
    },
    /// 远端同步/恢复对照计划已生成。
    SyncPlanReady {
        /// 对照弹窗模式。
        mode: SyncDialogMode,
        /// 计划结果。
        result: Result<Box<SyncPlan>, String>,
    },
    /// 云端整理计划已生成。
    MirrorPlanReady(Result<Box<CloudMirrorPlan>, String>),
    /// 对照决议应用完成。
    ApplySyncDone(Result<Box<FullSyncCommitResult>, String>),
    /// 云端整理执行完成。
    ApplyMirrorDone(Result<MirrorApplyResult, String>),
    /// 划词翻译真实探测完成。
    TranslatorTest(Result<String, String>),
    /// 期刊分区真实探测完成。
    JournalRankTest(Result<String, String>),
    /// 科研检索服务真实探测完成。
    ResearchSourcesTest(Result<String, String>),
    /// 调研库批量摘要回填完成。
    AbstractBackfillDone(Result<BackfillReport, String>),
    /// 设置中心拉取 AI 模型列表完成。
    AiModelsFetched { #[doc = "服务商下标。"] provider_idx: usize, #[doc = "拉取结果。"] result: Result<Vec<String>, String> },
    /// 设置中心测试 AI 模型完成。
    AiProviderTested(Result<String, String>),
    /// 阅读器后台划词翻译完成。
    ReaderTranslateDone {
        /// 目标阅读标签 ID。
        tab_id: String,
        /// 翻译服务商显示名。
        provider_label: String,
        /// 译文及状态或错误信息。
        result: Result<(String, String), String>,
    },
}

/// 后台任务通道、取消令牌、唤醒器与 15 分钟自动同步计时器。
pub struct BgRuntime {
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
            tx, rx, waker: None, active_cancel: None, in_flight: 0,
            last_auto_sync: Instant::now(), auto_sync_interval: AUTO_SYNC_INTERVAL,
        }
    }

    /// 触发新取消令牌并在后台线程执行任务，结束后经 `mpsc` + `SharedWaker` 通知主线程。
    pub fn spawn(&mut self, task: impl FnOnce(CancelToken) -> BgJobResult + Send + 'static) {
        let token = CancelToken::new();
        self.active_cancel = Some(token.clone());
        self.in_flight += 1;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = task(token);
            let _ = tx.send(result);
            if let Some(slot) = waker && let Ok(guard) = slot.lock() && let Some(w) = guard.as_ref() {
                w.wake();
            }
        });
    }

    /// 主动取消当前进行中的后台任务。
    pub fn cancel_active(&mut self) -> bool {
        if let Some(tok) = &self.active_cancel {
            tok.cancel();
            return true;
        }
        false
    }

    /// 非阻塞取出一条已完成的后台结果。
    pub fn try_recv(&mut self) -> Option<BgJobResult> {
        let item = self.rx.try_recv().ok()?;
        self.in_flight = self.in_flight.saturating_sub(1);
        if self.in_flight == 0 {
            self.active_cancel = None;
        }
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

    /// 轮询已完成的后台同步与探测结果并更新 UI 投影（主线程 0 阻塞）。
    pub fn poll_background_jobs(&mut self) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        while let Some(msg) = self.settings_rt.bg.try_recv() {
            self.apply_bg_result(msg, &mut fx);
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
        match msg {
            BgJobResult::WebDavTest(res) => match res {
                Ok(m) => { self.view.settings.webdav_test_status = m.clone(); fx.toast = Some(m); }
                Err(e) => { self.view.settings.webdav_test_status = format!("登录失败：{e}"); }
            },
            BgJobResult::RemoteInspect(res) => match res {
                Ok(m) => { self.view.settings.remote_status = m.clone(); fx.toast = Some(m); }
                Err(e) => { self.view.settings.remote_status = format!("查看失败：{e}"); }
            },
            BgJobResult::RunSyncDone { silent, result } => self.on_run_sync_done(silent, result, fx),
            BgJobResult::SyncPlanReady { mode, result } => match result {
                Ok(plan) => {
                    populate_plan_dialog(&plan, mode, &mut self.view.sync_dialogs);
                    self.settings_rt.active_sync_plan = Some(*plan);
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
                if !silent { populate_plan_dialog(&plan, SyncDialogMode::Merge, &mut self.view.sync_dialogs); }
                self.settings_rt.active_sync_plan = Some(*plan);
                self.view.settings.remote_status = "检测到同步冲突，请逐项确认".into();
                self.view.sync_status = "云同步待确认冲突".into();
            }
            Err(e) => {
                let msg = format!("同步失败：{e}");
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = "云同步失败（点击通知查看）".into();
                self.push_issue("error", msg.clone());
                if !silent { fx.toast = Some(msg); }
            }
        }
    }

    /// 处理同步对照提交完成事件（无感后台写入结束后主动回报结果与异常）。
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
                let msg = format!("后台云同步失败：{e}");
                self.view.sync_dialogs.plan_status = msg.clone();
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = "云同步失败".into();
                self.push_issue("error", msg.clone());
                fx.toast = Some(msg);
            }
        }
    }

    /// 处理云端整理执行完成事件。
    fn on_apply_mirror_done(&mut self, res: Result<MirrorApplyResult, String>, fx: &mut DispatchEffects) {
        self.view.settings.sync_running = false;
        match res {
            Ok(r) => {
                let ws = self.workspace_ref().clone();
                self.settings_rt.sync_base = Some(ws.clone());
                let _ = litboard_sync::save_sync_base(&self.settings_rt.config_dir, &ws);
                self.view.sync_dialogs.remote_plan_open = false;
                self.settings_rt.active_mirror_plan = None;
                let msg = format!("云端整理完成：归档多余附件 {} 项（目录：{}）", r.moved, r.archive_path);
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(e) => {
                let msg = format!("云端整理失败：{e}");
                self.view.sync_dialogs.plan_status = msg.clone();
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = "云端整理失败".into();
                self.push_issue("error", msg.clone());
                fx.toast = Some(msg);
            }
        }
    }

    /// 处理翻译、期刊分区、检索探测与摘要回填后台结果。
    fn apply_probe_bg_result(&mut self, msg: BgJobResult, fx: &mut DispatchEffects) {
        match msg {
            BgJobResult::TranslatorTest(res) => {
                self.view.settings.translator_test_status = res.unwrap_or_else(|e| format!("翻译连接失败：{e}"));
            }
            BgJobResult::JournalRankTest(res) => {
                self.view.settings.rank_test_status = res.unwrap_or_else(|e| format!("分区测试失败：{e}"));
            }
            BgJobResult::ResearchSourcesTest(res) => {
                self.view.settings.sources_test_status = res.unwrap_or_else(|e| format!("探测失败：{e}"));
            }
            BgJobResult::AbstractBackfillDone(res) => match res {
                Ok(rep) => {
                    self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir);
                    let suffix = if rep.rate_limited { "（遇 429 限流已暂停）" } else if rep.cancelled { "（已取消）" } else { "" };
                    let msg = format!("摘要回填完成：扫描 {} 篇，补全 {} 篇{suffix}", rep.scanned, rep.updated);
                    self.view.settings.research_status = msg.clone();
                    fx.toast = Some(msg);
                }
                Err(e) => { self.view.settings.research_status = format!("摘要回填失败：{e}"); }
            },
            BgJobResult::AiModelsFetched { provider_idx, result } => self.on_ai_models_fetched(provider_idx, result, fx),
            BgJobResult::AiProviderTested(res) => {
                let msg = res.unwrap_or_else(|e| format!("模型测试失败：{e}"));
                self.view.settings.ai_test_status = msg.clone();
                fx.toast = Some(msg);
            }
            BgJobResult::ReaderTranslateDone { tab_id, provider_label, result } => {
                self.apply_reader_translate_result(&tab_id, &provider_label, result, fx);
            }
            _ => {}
        }
    }
}
