//! 云同步、远端对照、冲突决议与云端整理动作分发器（接入 `litboard-sync`）。

use crate::actions_library::now_millis;
use crate::settings_webdav::{
    WebDavClient, apply_resolved_sync_plan, build_mirror_plan_from_remote,
    build_sync_plan_from_remote, build_webdav_options, execute_mirror_plan, export_conflicts_json,
    inspect_remote_summary, populate_mirror_dialog, populate_plan_dialog, test_webdav_login,
};
use crate::state::{AppState, DispatchEffects};
use litboard_platform::ClipboardAction;
use litboard_sync::{ConflictChoice, SyncMode, WebDavOptions, WebDavTransport};
use litboard_ui::{SettingsAction, SyncDialogMode};
use std::collections::BTreeMap;

impl AppState {
    /// 注入自定义 WebDAV 传输器（用于离线集成测试验证全链路同步与冲突对照）。
    pub fn set_webdav_transport(&mut self, transport: Box<dyn WebDavTransport + Send>) {
        self.settings_rt.webdav_override = Some(transport);
    }

    /// 处理云同步分组与远端同步对照弹窗的所有意图动作。
    pub(crate) fn dispatch_cloud_settings_action(
        &mut self,
        action: SettingsAction,
        fx: &mut DispatchEffects,
    ) {
        match action {
            SettingsAction::TestWebDav => self.handle_test_webdav(fx),
            SettingsAction::RunSyncNow => self.handle_run_sync_now(fx),
            SettingsAction::StopSync => {
                self.view.settings.sync_running = false;
                self.view.settings.remote_status = "已停止当前同步".into();
            }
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
                    if item.choice_local.is_none() {
                        item.choice_local = Some(use_local);
                    }
                }
            }
            SettingsAction::ApplyRemotePlan => self.handle_apply_remote_plan(fx),
            SettingsAction::ExportConflictsJson => self.handle_export_conflicts_json(fx),
            _ => {}
        }
    }

    /// 借用自定义或默认 `WebDavTransport` 执行一次远端操作。
    fn with_webdav<R>(
        &mut self,
        f: impl FnOnce(&mut dyn WebDavTransport, &WebDavOptions) -> Result<R, String>,
    ) -> Result<R, String> {
        let opts = build_webdav_options(&self.settings, self.credentials.as_ref())?;
        if let Some(mut custom) = self.settings_rt.webdav_override.take() {
            let res = f(custom.as_mut(), &opts);
            self.settings_rt.webdav_override = Some(custom);
            res
        } else {
            let mut client = WebDavClient::default();
            f(&mut client, &opts)
        }
    }

    /// 测试 WebDAV 登录连通性。
    fn handle_test_webdav(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        match self.with_webdav(|t, o| test_webdav_login(&mut TransportRef(t), o)) {
            Ok(msg) => {
                self.view.settings.webdav_test_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => {
                self.view.settings.webdav_test_status = format!("登录失败：{err}");
            }
        }
    }

    /// 先落盘设置再执行一次双向核对：无冲突则直接同步，有冲突则弹出对照窗口。
    fn handle_run_sync_now(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        self.view.settings.sync_running = true;
        let local = self.workspace_ref().clone();
        let base = self.settings_rt.sync_base.clone();
        let pins = self.settings_rt.sync_pins.clone();
        let res = self.with_webdav(|t, o| {
            let mut tr = TransportRef(t);
            let plan = build_sync_plan_from_remote(&mut tr, o, base, local, pins, SyncMode::Sync, now_millis())?;
            if plan.requires_resolution {
                return Ok((plan, None));
            }
            let applied = apply_resolved_sync_plan(&mut tr, o, &plan, &BTreeMap::new(), false)?;
            Ok((plan, Some(applied)))
        });
        self.view.settings.sync_running = false;
        match res {
            Ok((_plan, Some(applied))) => self.commit_applied_sync(applied, fx),
            Ok((plan, None)) => {
                populate_plan_dialog(&plan, SyncDialogMode::Merge, &mut self.view.sync_dialogs);
                self.settings_rt.active_sync_plan = Some(plan);
                self.view.settings.remote_status = "检测到同步冲突，请逐项确认".into();
            }
            Err(err) => {
                self.view.settings.remote_status = format!("同步失败：{err}");
            }
        }
    }

    /// 只读查看云端文献库与附件数量。
    fn handle_inspect_remote(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        match self.with_webdav(|t, o| inspect_remote_summary(&mut TransportRef(t), o)) {
            Ok(msg) => { self.view.settings.remote_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.remote_status = format!("查看失败：{err}"); }
        }
    }

    /// 生成「对比本机与云端」或「从云端恢复」对照计划并打开弹窗。
    fn handle_prepare_sync_plan(&mut self, mode: SyncMode, dialog_mode: SyncDialogMode, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let local = self.workspace_ref().clone();
        let base = self.settings_rt.sync_base.clone();
        let pins = self.settings_rt.sync_pins.clone();
        match self.with_webdav(|t, o| {
            build_sync_plan_from_remote(&mut TransportRef(t), o, base, local, pins, mode, now_millis())
        }) {
            Ok(plan) => {
                populate_plan_dialog(&plan, dialog_mode, &mut self.view.sync_dialogs);
                self.settings_rt.active_sync_plan = Some(plan);
            }
            Err(err) => { self.view.settings.remote_status = format!("生成对照计划失败：{err}"); }
        }
    }

    /// 生成「以本机为准整理云端」计划并打开二次确认弹窗。
    fn handle_prepare_mirror(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let local = self.workspace_ref().clone();
        let plan_id = format!("plan_{}", now_millis());
        match self.with_webdav(|t, o| build_mirror_plan_from_remote(&mut TransportRef(t), o, &local, &plan_id)) {
            Ok(plan) => {
                populate_mirror_dialog(&plan, &mut self.view.sync_dialogs);
                self.settings_rt.active_mirror_plan = Some(plan);
            }
            Err(err) => { self.view.settings.remote_status = format!("生成整理计划失败：{err}"); }
        }
    }

    /// 应用对照弹窗中的冲突决议或云端整理确认并写回远端与本机。
    fn handle_apply_remote_plan(&mut self, fx: &mut DispatchEffects) {
        if self.view.sync_dialogs.mode == SyncDialogMode::Mirror {
            self.apply_active_mirror_plan(fx);
            return;
        }
        let Some(plan) = self.settings_rt.active_sync_plan.clone() else { return };
        let mut choices = BTreeMap::new();
        for item in &self.view.sync_dialogs.conflicts {
            if let Some(use_local) = item.choice_local {
                choices.insert(
                    item.conflict_id.clone(),
                    if use_local { ConflictChoice::Local } else { ConflictChoice::Remote },
                );
            }
        }
        let allow_bulk = self.view.sync_dialogs.allow_bulk_delete;
        match self.with_webdav(|t, o| apply_resolved_sync_plan(&mut TransportRef(t), o, &plan, &choices, allow_bulk)) {
            Ok(applied) => {
                self.view.sync_dialogs.report_items = self.view.sync_dialogs.conflicts.clone();
                self.view.sync_dialogs.remote_plan_open = false;
                self.settings_rt.active_sync_plan = None;
                self.commit_applied_sync(applied, fx);
            }
            Err(err) => { self.view.sync_dialogs.plan_status = format!("提交失败：{err}"); }
        }
    }

    /// 执行云端整理计划（校验确认复选框后提交 WebDAV）。
    fn apply_active_mirror_plan(&mut self, fx: &mut DispatchEffects) {
        let Some(plan) = self.settings_rt.active_mirror_plan.clone() else { return };
        let local = self.workspace_ref().clone();
        let confirm = self.view.sync_dialogs.mirror_confirm;
        let archive = self.view.sync_dialogs.mirror_cleanup;
        match self.with_webdav(|t, o| {
            execute_mirror_plan(&mut TransportRef(t), o, &plan, &local, confirm, archive, now_millis())
        }) {
            Ok(res) => {
                self.view.sync_dialogs.remote_plan_open = false;
                self.settings_rt.active_mirror_plan = None;
                let msg = format!("云端整理完成：归档多余附件 {} 项（目录：{}）", res.moved, res.archive_path);
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.sync_dialogs.plan_status = format!("整理失败：{err}"); }
        }
    }

    /// 将已应用的同步结果写入本机工作区、更新基线与 pins。
    fn commit_applied_sync(&mut self, applied: litboard_sync::AppliedSyncPlan, fx: &mut DispatchEffects) {
        if let Some(svc) = &mut self.library {
            let _ = svc.replace_all(applied.local_workspace.clone());
        } else {
            self.memory_ws = applied.local_workspace.clone();
        }
        self.settings_rt.sync_base = Some(applied.cloud_workspace);
        self.settings_rt.sync_pins = applied.pins;
        self.rebuild_projection();
        let msg = format!("云同步完成（当前 {} 篇文献）", self.workspace_ref().papers.len());
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 导出冲突对照或报告 JSON 到剪贴板。
    fn handle_export_conflicts_json(&mut self, fx: &mut DispatchEffects) {
        let src = if !self.view.sync_dialogs.conflicts.is_empty() {
            &self.view.sync_dialogs.conflicts
        } else {
            &self.view.sync_dialogs.report_items
        };
        let json = export_conflicts_json(src);
        self.view.sync_dialogs.plan_status = format!("已导出 {} 条冲突记录 JSON", src.len());
        self.view.sync_dialogs.report_status = self.view.sync_dialogs.plan_status.clone();
        fx.clipboard = Some(ClipboardAction::CopyText(json));
        fx.toast = Some("冲突对照 JSON 已复制到剪贴板".into());
    }
}

/// 将 `&mut dyn WebDavTransport` 适配为泛型 `WebDavTransport` 的轻量包装。
struct TransportRef<'a>(&'a mut dyn WebDavTransport);

impl WebDavTransport for TransportRef<'_> {
    fn execute(&mut self, request: litboard_sync::WebDavRequest) -> Result<litboard_sync::WebDavResponse, litboard_sync::SyncError> {
        self.0.execute(request)
    }
}
