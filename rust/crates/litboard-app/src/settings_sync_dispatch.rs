//! 非阻塞 WebDAV 云同步、远端对照、取消中止与 15 分钟自动同步动作分发器。

use crate::actions_library::now_millis;
use crate::app_settings::save_settings_atomic;
use crate::settings_bg::{BgJobResult, RunSyncOutcome};
use crate::settings_projection::project_settings_view;
use crate::settings_webdav::{
    WebDavClient, apply_portable_config_to_app, apply_resolved_sync_plan,
    build_mirror_plan_from_remote, build_sync_plan_from_remote, build_webdav_options,
    build_webdav_sync_env, execute_mirror_plan, export_conflicts_json, inspect_remote_summary,
    test_webdav_login,
};
use crate::state::{AppState, DispatchEffects};
use litboard_net::CancelToken;
use litboard_platform::ClipboardAction;
use litboard_sync::{
    ConflictChoice, FullSyncCommitResult, SyncError, SyncMode, WebDavRequest, WebDavResponse,
    WebDavTransport, save_sync_base, save_sync_pins,
};
use litboard_ui::{SettingsAction, SyncDialogMode};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type SharedTransport = Arc<Mutex<Box<dyn WebDavTransport + Send>>>;

impl AppState {
    /// 注入自定义 WebDAV 传输器（供离线集成测试在后台线程中验证完整同步与取消链路）。
    pub fn set_webdav_transport(&mut self, transport: Box<dyn WebDavTransport + Send>) {
        self.settings_rt.webdav_override = Some(Arc::new(Mutex::new(transport)));
    }

    /// 调整自动同步间隔（生产默认 15 分钟，供测试加速验证）。
    pub fn set_auto_sync_interval(&mut self, interval: Duration) {
        self.settings_rt.bg.auto_sync_interval = interval;
    }

    /// 检查是否达到 15 分钟自动同步间隔；满足条件时在后台静默核对一次。
    pub fn maybe_trigger_auto_sync(&mut self) {
        if !self.settings.auto_sync || self.settings_rt.bg.in_flight > 0 { return; }
        if self.settings_rt.bg.last_auto_sync.elapsed() < self.settings_rt.bg.auto_sync_interval { return; }
        self.settings_rt.bg.last_auto_sync = Instant::now();
        if build_webdav_options(&self.settings, self.credentials.as_ref()).is_err() { return; }
        self.spawn_run_sync(true);
    }

    /// 处理云同步分组与远端同步对照弹窗的所有意图动作（均非阻塞后台执行）。
    pub(crate) fn dispatch_cloud_settings_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::TestWebDav => self.handle_test_webdav(fx),
            SettingsAction::RunSyncNow => { self.save_settings_now(fx); self.spawn_run_sync(false); }
            SettingsAction::StopSync => self.handle_stop_sync(fx),
            SettingsAction::InspectRemote => self.handle_inspect_remote(fx),
            SettingsAction::PrepareRemoteRestore => self.handle_prepare_sync_plan(SyncMode::Restore, SyncDialogMode::Restore, fx),
            SettingsAction::PrepareRemoteMerge => self.handle_prepare_sync_plan(SyncMode::Sync, SyncDialogMode::Merge, fx),
            SettingsAction::PrepareRemoteMirror => self.handle_prepare_mirror(fx),
            SettingsAction::SetConflictChoice { conflict_id, use_local } => {
                if let Some(item) = self.view.sync_dialogs.conflicts.iter_mut().find(|c| c.conflict_id == conflict_id) {
                    item.choice_local = Some(use_local);
                }
            }
            SettingsAction::ResolveAllUnresolved { use_local } => {
                for item in &mut self.view.sync_dialogs.conflicts {
                    if item.choice_local.is_none() { item.choice_local = Some(use_local); }
                }
            }
            SettingsAction::ApplyRemotePlan => self.handle_apply_remote_plan(fx),
            SettingsAction::ExportConflictsJson => self.handle_export_conflicts_json(fx),
            _ => {}
        }
    }

    /// 触发 `CancelToken::cancel()` 真中止正在运行的后台同步任务。
    fn handle_stop_sync(&mut self, fx: &mut DispatchEffects) {
        let cancelled = self.settings_rt.bg.cancel_active();
        self.view.settings.sync_running = false;
        self.view.settings.remote_status = if cancelled { "已发送中止信号，正在停止同步".into() } else { "当前无运行中的同步任务".into() };
        fx.toast = Some(self.view.settings.remote_status.clone());
    }

    /// 构造当前后台同步上下文（测试桩模式下关闭真实线程休眠）。
    fn make_sync_env(&self) -> Result<crate::settings_webdav::WebDavSyncEnv, String> {
        let sleep_enabled = self.settings_rt.webdav_override.is_none();
        build_webdav_sync_env(&self.settings, self.credentials.as_ref(), &self.settings_rt.config_dir, sleep_enabled)
    }

    /// 后台非阻塞测试 WebDAV 登录。
    fn handle_test_webdav(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() {
            Ok(e) => e, Err(e) => { self.view.settings.webdav_test_status = format!("登录失败：{e}"); return; }
        };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.webdav_test_status = "正在后台测试 WebDAV 登录…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let mut tr = BgTransport::new(override_tr, cancel);
            BgJobResult::WebDavTest(test_webdav_login(&mut tr, &env))
        });
    }

    /// 后台非阻塞执行一次双向核对（`silent=true` 用于 15 分钟自动同步）。
    fn spawn_run_sync(&mut self, silent: bool) {
        let env = match self.make_sync_env() {
            Ok(e) => e, Err(e) => { if !silent { self.view.settings.remote_status = format!("同步失败：{e}"); } return; }
        };
        self.view.settings.sync_running = true;
        if !silent { self.view.settings.remote_status = "正在后台双向同步…".into(); }
        let (local, base, pins) = (self.workspace_ref().clone(), self.settings_rt.sync_base.clone(), self.settings_rt.sync_pins.clone());
        let override_tr = self.settings_rt.webdav_override.clone();
        self.settings_rt.bg.last_auto_sync = Instant::now();
        self.settings_rt.bg.spawn(move |cancel| {
            let tr_plan = BgTransport::new(override_tr.clone(), cancel.clone());
            let res = build_sync_plan_from_remote(tr_plan, &env, base, local, pins, SyncMode::Sync, now_millis()).and_then(|plan| {
                if plan.requires_resolution { return Ok(RunSyncOutcome::NeedsResolution(Box::new(plan))); }
                let tr_apply = BgTransport::new(override_tr, cancel);
                apply_resolved_sync_plan(tr_apply, &env, &plan, &BTreeMap::new(), false)
                    .map(|a| RunSyncOutcome::Applied(Box::new(a)))
            });
            BgJobResult::RunSyncDone { silent, result: res }
        });
    }

    /// 后台只读查看云端文献库与附件数量。
    fn handle_inspect_remote(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() {
            Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("查看失败：{e}"); return; }
        };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.remote_status = "正在读取云端内容…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let tr = BgTransport::new(override_tr, cancel);
            BgJobResult::RemoteInspect(inspect_remote_summary(tr, &env))
        });
    }

    /// 后台生成「对比本机与云端」或「从云端恢复」对照计划。
    fn handle_prepare_sync_plan(&mut self, mode: SyncMode, dialog_mode: SyncDialogMode, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() {
            Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("生成对照计划失败：{e}"); return; }
        };
        let (local, base, pins) = (self.workspace_ref().clone(), self.settings_rt.sync_base.clone(), self.settings_rt.sync_pins.clone());
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.remote_status = "正在后台生成同步对照计划…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let tr = BgTransport::new(override_tr, cancel);
            let result = build_sync_plan_from_remote(tr, &env, base, local, pins, mode, now_millis()).map(Box::new);
            BgJobResult::SyncPlanReady { mode: dialog_mode, result }
        });
    }

    /// 后台生成「以本机为准整理云端」计划。
    fn handle_prepare_mirror(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let opts = match build_webdav_options(&self.settings, self.credentials.as_ref()) {
            Ok(o) => o, Err(e) => { self.view.settings.remote_status = format!("生成整理计划失败：{e}"); return; }
        };
        let (local, plan_id) = (self.workspace_ref().clone(), format!("plan_{}", now_millis()));
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.remote_status = "正在后台生成云端整理预览…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let mut tr = BgTransport::new(override_tr, cancel);
            BgJobResult::MirrorPlanReady(build_mirror_plan_from_remote(&mut tr, &opts, &local, &plan_id).map(Box::new))
        });
    }

    /// 后台提交对照弹窗决议或云端整理确认。
    fn handle_apply_remote_plan(&mut self, _fx: &mut DispatchEffects) {
        if self.view.sync_dialogs.mode == SyncDialogMode::Mirror { self.apply_active_mirror_plan(); return; }
        let Some(plan) = self.settings_rt.active_sync_plan.clone() else { return };
        let env = match self.make_sync_env() {
            Ok(e) => e, Err(e) => { self.view.sync_dialogs.plan_status = format!("提交失败：{e}"); return; }
        };
        let mut choices = BTreeMap::new();
        for item in &self.view.sync_dialogs.conflicts {
            if let Some(use_local) = item.choice_local {
                choices.insert(item.conflict_id.clone(), if use_local { ConflictChoice::Local } else { ConflictChoice::Remote });
            }
        }
        let allow_bulk = self.view.sync_dialogs.allow_bulk_delete;
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.plan_status = "正在后台应用决议并写入云端…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let tr = BgTransport::new(override_tr, cancel);
            BgJobResult::ApplySyncDone(apply_resolved_sync_plan(tr, &env, &plan, &choices, allow_bulk).map(Box::new))
        });
    }

    /// 后台执行云端整理计划（校验确认复选框后提交 WebDAV）。
    fn apply_active_mirror_plan(&mut self) {
        let Some(plan) = self.settings_rt.active_mirror_plan.clone() else { return };
        let opts = match build_webdav_options(&self.settings, self.credentials.as_ref()) {
            Ok(o) => o, Err(e) => { self.view.sync_dialogs.plan_status = format!("整理失败：{e}"); return; }
        };
        let (local, confirm, archive) = (self.workspace_ref().clone(), self.view.sync_dialogs.mirror_confirm, self.view.sync_dialogs.mirror_cleanup);
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.plan_status = "正在后台整理云端…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            let mut tr = BgTransport::new(override_tr, cancel);
            BgJobResult::ApplyMirrorDone(execute_mirror_plan(&mut tr, &opts, &plan, &local, confirm, archive, now_millis()))
        });
    }

    /// 将已应用的同步结果写入本机工作区、持久化基线与 pins，并合并加密便携配置。
    pub(crate) fn commit_applied_sync(&mut self, commit: FullSyncCommitResult, fx: &mut DispatchEffects) {
        if let Some(svc) = &mut self.library { let _ = svc.replace_all(commit.applied.local_workspace.clone()); }
        else { self.memory_ws = commit.applied.local_workspace.clone(); }
        let _ = save_sync_base(&self.settings_rt.config_dir, &commit.applied.cloud_workspace);
        let _ = save_sync_pins(&self.settings_rt.config_dir, &commit.applied.pins);
        self.settings_rt.sync_base = Some(commit.applied.cloud_workspace);
        self.settings_rt.sync_pins = commit.applied.pins;
        if let Some(merged) = commit.portable_merged {
            apply_portable_config_to_app(&mut self.settings, self.credentials.as_ref(), &merged);
            let _ = save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
            self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        }
        self.rebuild_projection();
        let a = &commit.assets;
        let asset_note = if a.uploaded + a.downloaded + a.failures.len() > 0 {
            format!("，附件 上传{}/下载{}/失败{}", a.uploaded, a.downloaded, a.failures.len())
        } else { String::new() };
        let msg = format!("云同步完成（当前 {} 篇文献{asset_note}）", self.workspace_ref().papers.len());
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 导出冲突对照或报告 JSON 到剪贴板。
    fn handle_export_conflicts_json(&mut self, fx: &mut DispatchEffects) {
        let src = if !self.view.sync_dialogs.conflicts.is_empty() { &self.view.sync_dialogs.conflicts } else { &self.view.sync_dialogs.report_items };
        let json = export_conflicts_json(src);
        self.view.sync_dialogs.plan_status = format!("已导出 {} 条冲突记录 JSON", src.len());
        self.view.sync_dialogs.report_status = self.view.sync_dialogs.plan_status.clone();
        fx.clipboard = Some(ClipboardAction::CopyText(json));
        fx.toast = Some("冲突对照 JSON 已复制到剪贴板".into());
    }
}

/// 后台线程统一 WebDAV 传输包装：默认走纯 Rust `WebDavClient`，测试走注入桩并检测取消令牌。
struct BgTransport {
    override_tr: Option<SharedTransport>,
    client: WebDavClient,
    cancel: CancelToken,
}

impl BgTransport {
    /// 构造后台 WebDAV 传输包装器。
    fn new(override_tr: Option<SharedTransport>, cancel: CancelToken) -> Self {
        Self { override_tr, client: WebDavClient::new(Some(cancel.clone())), cancel }
    }
}

impl WebDavTransport for BgTransport {
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if self.cancel.is_cancelled() { return Err(SyncError::Transport("已取消同步请求".into())); }
        if let Some(shared) = &self.override_tr {
            let mut guard = shared.lock().map_err(|_| SyncError::Transport("transport lock poisoned".into()))?;
            let resp = guard.execute(request)?;
            if self.cancel.is_cancelled() { return Err(SyncError::Transport("已取消同步请求".into())); }
            return Ok(resp);
        }
        self.client.execute(request)
    }
}
