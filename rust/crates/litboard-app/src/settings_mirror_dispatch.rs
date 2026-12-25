//! 云端整理的预览、确认与后台执行调度。
use super::{AppState, BgJobResult, BgTransport, DispatchEffects, now_millis, remote_key};
use crate::settings_webdav::{build_mirror_plan_from_remote, execute_mirror_plan};

impl AppState {
    /// 后台生成以本机为准的整理计划。
    pub(super) fn handle_prepare_mirror(&mut self, fx: &mut DispatchEffects) {
        if !self.save_settings_checked(fx) { return; }
        let env = match self.make_sync_env() { Ok(o) => o, Err(e) => { self.view.settings.remote_status = format!("生成整理计划失败：{e}"); return; } };
        if !self.begin_sync(false) { return; }
        self.settings_rt.bg.sync_target = Some(remote_key(&env.opts));
        let (local, plan_id, override_tr) = (self.workspace_ref().clone(), format!("plan_{}", now_millis()), self.settings_rt.webdav_override.clone());
        self.view.settings.remote_status = "正在后台生成云端整理预览…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::MirrorPlanReady(build_mirror_plan_from_remote(BgTransport::new(override_tr, cancel), &env, &local, &plan_id).map(Box::new)));
    }

    /// 确认后执行整理，废弃已提交的旧预览。
    pub(super) fn apply_active_mirror_plan(&mut self, fx: &mut DispatchEffects) {
        let Some(plan) = self.settings_rt.active_mirror_plan.clone().filter(|_| self.view.sync_dialogs.remote_plan_open) else { return };
        if !self.view.sync_dialogs.mirror_confirm {
            self.view.sync_dialogs.plan_status = "整理失败：请先明确确认以本机文献库为准".into();
            return;
        }
        let env = match self.make_sync_env() { Ok(o) => o, Err(e) => { self.view.sync_dialogs.plan_status = format!("整理失败：{e}"); return; } };
        if !self.sync_plan_target_matches(&remote_key(&env.opts)) || !self.begin_sync(true) { return; }
        let (local, archive, override_tr) = (self.workspace_ref().clone(), self.view.sync_dialogs.mirror_cleanup, self.settings_rt.webdav_override.clone());
        self.settings_rt.active_mirror_plan = None;
        self.settings_rt.bg.sync_resume = None;
        if let Ok(mut slot) = self.settings_rt.sync_progress.lock() { *slot = None; }
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.remote_plan_open = false;
        self.view.sync_dialogs.plan_status = "已转入后台整理云端…".into();
        self.view.settings.remote_status = "已转入后台整理云端，可继续正常使用…".into();
        self.view.sync_status = "正在后台整理云端…".into();
        fx.toast = Some("已转入后台整理云端".into());
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::ApplyMirrorDone(execute_mirror_plan(BgTransport::new(override_tr, cancel), &env, &plan, &local, true, archive, now_millis()).map(Box::new)));
    }
}
