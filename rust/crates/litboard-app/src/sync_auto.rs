//! 编辑防抖、定期核对与限流到期续传。

use super::*;
use litboard_sync::{get_folder_pacer_state, unix_now_ms, ledger_store::load_remote_ledger};

const EDIT_DEBOUNCE: Duration = Duration::from_secs(5);

impl AppState {
    /// 获取当前生效的编辑防抖时长。
    pub(super) fn edit_debounce(&self) -> Duration {
        self.housekeeping.edit_debounce.unwrap_or(EDIT_DEBOUNCE)
    }

    /// 调整编辑防抖时长（生产默认 5 秒，供测试加速验证）。
    pub fn set_edit_debounce(&mut self, delay: Duration) {
        self.housekeeping.edit_debounce = Some(delay);
    }

    /// 获取本机已成功提交的库版本。
    pub(super) fn sync_commit_revision(&self) -> Option<u64> {
        self.library.as_ref().and_then(|svc| svc.commit_revision().ok())
    }

    /// 登记实际库保存，合并连续编辑。
    pub(crate) fn observe_sync_edits(&mut self) {
        let revision = self.sync_commit_revision();
        let bg = &mut self.settings_rt.bg;
        if !self.settings.auto_sync && bg.sync_edit.as_ref().is_some_and(|(_, _, manual, _)| !manual) {
            bg.sync_edit = None;
        }
        let previous = self.settings_rt.bg.sync_observed_commit;
        if self.has_unsaved_library_changes() || previous == revision { return; }
        self.settings_rt.bg.sync_observed_commit = revision;
        if self.settings_rt.bg.sync_start_commit != revision
            && let Some(stale) = &self.settings_rt.bg.sync_stale { stale.cancel(); }
        if self.settings.auto_sync && revision > previous
            && let Ok(opts) = build_webdav_options(&self.settings, self.credentials.as_ref()) {
            let delay = self.edit_debounce();
            self.settings_rt.bg.sync_edit = Some((remote_key(&opts), Instant::now() + delay, false, false));
        }
    }

    /// 同步写库后更新观察版本，避免自触发。
    pub(crate) fn acknowledge_sync_edits(&mut self) {
        self.settings_rt.bg.sync_observed_commit = self.sync_commit_revision();
    }

    /// 并发保存后按来源重新排队：手动最多一次，自动持续顺延。
    pub(super) fn requeue_concurrent_sync(&mut self) -> bool {
        let bg = &self.settings_rt.bg;
        if (!bg.sync_manual && !self.settings.auto_sync) || (bg.sync_manual && bg.sync_retry)
            || self.has_unsaved_library_changes() || bg.sync_start_commit == self.sync_commit_revision() {
            return false;
        }
        let Some(key) = bg.sync_target.clone() else { return false };
        let manual = bg.sync_manual;
        let delay = self.edit_debounce();
        self.acknowledge_sync_edits();
        self.settings_rt.bg.sync_edit = Some((key, Instant::now() + delay, manual, manual));
        self.settings_rt.bg.sync_retry = manual;
        true
    }

    /// 空闲时执行到期编辑或周期同步。
    pub fn maybe_trigger_auto_sync(&mut self) {
        self.observe_sync_edits();
        if self.sync_timer_blocked() { return; }
        if self.next_auto_sync_delay().is_none_or(|delay| !delay.is_zero()) { return; }
        let Ok(opts) = build_webdav_options(&self.settings, self.credentials.as_ref()) else {
            self.settings_rt.bg.sync_resume = None;
            self.view.sync_dialogs.resume_pending = false;
            self.settings_rt.bg.sync_edit = None;
            self.settings_rt.bg.last_auto_sync = Instant::now();
            return;
        };
        let key = remote_key(&opts);
        self.clear_stale_sync_timers(&key);
        if self.next_auto_sync_delay().is_none_or(|delay| !delay.is_zero()) { return; }
        let (manual, retry) = self.settings_rt.bg.sync_resume.take().map(|(_, _, manual, retry)| (manual, retry))
            .or_else(|| self.settings_rt.bg.sync_edit.as_ref().map(|(_, _, manual, retry)| (*manual, *retry)))
            .unwrap_or((false, false));
        self.settings_rt.bg.sync_edit = None;
        self.view.sync_dialogs.resume_pending = false;
        self.start_run_sync(true, manual, retry);
    }

    /// 清理账号不符或已关闭的计时器。
    fn clear_stale_sync_timers(&mut self, key: &str) {
        let bg = &mut self.settings_rt.bg;
        if bg.sync_resume.as_ref().is_some_and(|(k, _, manual, _)| k != key || (!manual && !self.settings.auto_sync)) {
            bg.sync_resume = None;
            self.view.sync_dialogs.resume_pending = false;
        }
        if bg.sync_edit.as_ref().is_some_and(|(k, _, manual, _)| k != key || (!manual && !self.settings.auto_sync)) {
            bg.sync_edit = None;
        }
    }

    /// 按同源限流台账登记续传时刻。
    pub(crate) fn schedule_sync_resume(&mut self) -> bool {
        let Some(key) = self.settings_rt.bg.sync_target.clone() else { return false };
        let bg = &mut self.settings_rt.bg;
        if !bg.sync_manual && !self.settings.auto_sync { return false; }
        let Ok(opts) = build_webdav_options(&self.settings, self.credentials.as_ref()) else { return false };
        if remote_key(&opts) != key { return false; }
        let state = get_folder_pacer_state(&load_remote_ledger(&self.settings_rt.config_dir, &opts), &opts.folder_url);
        if state.resume_at <= unix_now_ms() { return false; }
        bg.sync_resume = Some((key, state.resume_at, bg.sync_manual, bg.sync_retry));
        self.view.sync_dialogs.resume_pending = true;
        true
    }

    /// 显示暂停后的同源续传状态。
    pub(crate) fn show_sync_pause(&mut self, error: &str, silent: bool, plan: bool, fx: &mut DispatchEffects) -> bool {
        if !self.schedule_sync_resume() { return false; }
        let msg = format!("同步已暂停：{error}；额度恢复后自动续传");
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = msg.clone();
        if plan { self.view.sync_dialogs.plan_status = msg.clone(); }
        if !silent { fx.toast = Some(msg); }
        true
    }

    /// 清空同步计时并确认当前库版本。
    pub(crate) fn clear_sync_timers(&mut self) -> bool {
        self.acknowledge_sync_edits();
        let bg = &mut self.settings_rt.bg;
        let paused = bg.sync_resume.take().is_some() | bg.sync_edit.take().is_some();
        self.view.sync_dialogs.resume_pending = false;
        bg.last_auto_sync = Instant::now();
        paused
    }

    /// 冻结已保存的 WebDAV 设置身份。
    pub(crate) fn sync_settings_identity(&self) -> (String, String, String) {
        (self.settings.webdav_url.clone(), self.settings.webdav_user.clone(), self.settings.webdav_folder.clone())
    }

    /// 换端废弃旧任务，禁用时停止自动任务。
    pub(crate) fn sync_settings_changed(&mut self, previous: (String, String, String)) {
        let switched = self.sync_settings_identity() != previous;
        if switched || !self.settings.auto_sync {
            let bg = &mut self.settings_rt.bg;
            if (switched || !bg.sync_manual) && let Some(cancel) = &bg.sync_cancel { cancel.cancel(); }
            if switched || bg.sync_resume.as_ref().is_some_and(|(_, _, manual, _)| !manual) {
                bg.sync_resume = None;
                self.view.sync_dialogs.resume_pending = false;
            }
            if switched || bg.sync_edit.as_ref().is_some_and(|(_, _, manual, _)| !manual) { bg.sync_edit = None; }
        }
        if switched {
            self.acknowledge_sync_edits();
            self.settings_rt.bg.last_auto_sync = Instant::now();
            self.settings_rt.active_sync_plan = None;
            self.settings_rt.active_mirror_plan = None;
            self.settings_rt.bg.plan_revision = None;
            let preview = self.view.sync_dialogs.remote_plan_open;
            self.view.sync_dialogs = Default::default();
            let message = "云端账号或目录已变化，请重新生成对照计划";
            if preview { self.view.sync_dialogs.plan_status = message.into(); }
            self.view.settings.remote_status = message.into();
            self.view.sync_status = message.into();
        }
    }

    /// 避免未落库、更新安装或后台在途时调度。
    fn sync_timer_blocked(&self) -> bool {
        let bg = &self.settings_rt.bg;
        self.housekeeping.pending_install_after_sync || self.housekeeping.installing_update
            || self.view.sync_dialogs.remote_plan_open || bg.sync_revision.is_some()
            || bg.webdav_read_busy || self.has_unsaved_library_changes()
    }

    /// 计算下次唤醒，限流优先于编辑。
    pub fn next_auto_sync_delay(&self) -> Option<Duration> {
        if self.sync_timer_blocked() { return None; }
        let bg = &self.settings_rt.bg;
        let edit = bg.sync_edit.as_ref().filter(|(_, _, manual, _)| *manual || self.settings.auto_sync)
            .map(|(_, at, _, _)| at.saturating_duration_since(Instant::now()));
        if let Some((_, at, manual, _)) = &bg.sync_resume && (*manual || self.settings.auto_sync) {
            return Some(Duration::from_millis(at.saturating_sub(unix_now_ms())).max(edit.unwrap_or_default()));
        }
        edit.or_else(|| self.settings.auto_sync.then(|| bg.auto_sync_interval.saturating_sub(bg.last_auto_sync.elapsed())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造开启自动同步的内存测试状态。
    fn test_state(interval: Duration) -> AppState {
        let mut app = AppState::with_synthetic_count(0);
        app.settings.auto_sync = true;
        app.settings.webdav_url = "https://dav.example.com/dav".into();
        app.settings.webdav_user = "mock".into();
        app.settings_rt.bg.auto_sync_interval = interval;
        app
    }

    /// 模拟长耗时同步结束后重置为完整间隔。
    #[test]
    fn completed_sync_resets_fixed_delay_interval() {
        let interval = Duration::from_secs(15 * 60);
        let mut app = test_state(interval);
        let cases = [
            BgJobResult::RunSyncDone { silent: true, result: Err("offline".into()) },
            BgJobResult::ApplySyncDone(Err("simulated".into())),
            BgJobResult::MirrorPlanReady(Err("cancelled".into())),
        ];
        for msg in cases {
            app.settings_rt.bg.last_auto_sync = Instant::now() - Duration::from_secs(20 * 60);
            assert_eq!(app.next_auto_sync_delay(), Some(Duration::ZERO));
            let mut fx = DispatchEffects::default();
            let _ = app.accept_sync_result(&msg, &mut fx);
            let delay = app.next_auto_sync_delay().expect("delay after completion");
            assert!(delay > interval - Duration::from_secs(5), "too short: {delay:?}");
        }
    }

    /// 非同步后台任务完成时不得重置计时器。
    #[test]
    fn non_sync_job_keeps_existing_auto_sync_timer() {
        let mut app = test_state(Duration::from_secs(15 * 60));
        app.settings_rt.bg.last_auto_sync = Instant::now() - Duration::from_secs(20 * 60);
        let mut fx = DispatchEffects::default();
        assert!(app.accept_sync_result(&BgJobResult::PdfExported("ok".into()), &mut fx));
        assert_eq!(app.next_auto_sync_delay(), Some(Duration::ZERO));
    }

    /// 并发编辑防抖和限流续传仍优先于固定间隔。
    #[test]
    fn edit_and_resume_keep_precedence_after_reset() {
        let mut app = test_state(Duration::from_secs(15 * 60));
        app.settings_rt.bg.last_auto_sync = Instant::now() - Duration::from_secs(20 * 60);
        let mut fx = DispatchEffects::default();
        let msg = BgJobResult::RunSyncDone { silent: true, result: Err("offline".into()) };
        let _ = app.accept_sync_result(&msg, &mut fx);
        app.settings_rt.bg.sync_edit = Some(("k".into(), Instant::now() + Duration::from_secs(2), true, false));
        assert!(app.next_auto_sync_delay().unwrap() <= Duration::from_secs(2));
        app.settings_rt.bg.sync_resume = Some(("k".into(), unix_now_ms() + 60_000, true, false));
        assert!(app.next_auto_sync_delay().unwrap() >= Duration::from_secs(55));
    }

    /// 持久化分区密钥重开后不排队自动补查，显式保存新密钥后才排队。
    #[test]
    fn startup_hydration_sets_credentials_without_auto_rank_flag() {
        let dir = tempfile::tempdir().unwrap();
        let (cfg, lib) = (dir.path().join("cfg"), dir.path().join("lib"));
        let mut first = AppState::open_library(&cfg, &lib).unwrap();
        first.view.settings.rank_provider = "easyscholar".into();
        first.view.settings.rank_key_draft = "persisted_key".into();
        let mut fx = DispatchEffects::default();
        assert!(first.save_settings_checked(&mut fx));
        assert!(first.integrations.enrich.pending_auto_rank_refresh);
        drop(first);

        let mut reopened = AppState::open_library(&cfg, &lib).unwrap();
        assert_eq!(reopened.integrations.enrich.credentials().journal_api_key, "persisted_key");
        assert!(!reopened.integrations.enrich.pending_auto_rank_refresh);
        assert_eq!(reopened.sync_commit_revision(), Some(0));
        assert_eq!(reopened.settings_rt.bg.sync_observed_commit, Some(0));
        reopened.view.settings.rank_key_draft = "explicit_new_key".into();
        assert!(reopened.save_settings_checked(&mut fx));
        assert!(reopened.integrations.enrich.pending_auto_rank_refresh);
    }

    /// 写回抑制应推进观察版本并清除非手动防抖，保留手动重试。
    #[test]
    fn writeback_echo_suppression_clears_auto_edit_and_keeps_manual() {
        let mut app = test_state(Duration::from_secs(60));
        let soon = Instant::now() + Duration::from_secs(1);
        app.settings_rt.bg.sync_edit = Some(("k".into(), soon, false, false));
        app.suppress_sync_writeback_echo();
        assert!(app.settings_rt.bg.sync_edit.is_none());
        assert_eq!(app.settings_rt.bg.sync_observed_commit, app.sync_commit_revision());
        app.settings_rt.bg.sync_edit = Some(("k".into(), soon, true, true));
        app.suppress_sync_writeback_echo();
        assert!(app.settings_rt.bg.sync_edit.is_some());
    }
}
