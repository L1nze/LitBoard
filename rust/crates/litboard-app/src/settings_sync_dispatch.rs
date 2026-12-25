//! 非阻塞 WebDAV 云同步、三态逐项冲突对照、Zotero 两步向导与 15 分钟自动同步动作分发器。

use crate::actions_library::now_millis;
#[path = "sync_commit.rs"]
mod sync_commit;
#[path = "sync_auto.rs"]
mod sync_auto;
pub(crate) use sync_commit::Revision;
use crate::settings_bg::{BgJobResult, RunSyncOutcome};
#[path = "sync_zotero.rs"]
mod sync_zotero;
#[path = "settings_mirror_dispatch.rs"]
mod mirror_dispatch;
#[path = "settings_sync_transport.rs"]
mod transport;
use transport::BgTransport;
use crate::settings_webdav::{
    WebDavClient, apply_resolved_sync_plan_with_progress,
    build_sync_plan_for_run, build_sync_plan_from_remote, build_webdav_options,
    build_webdav_sync_env, export_conflicts_json, inspect_remote_summary,
    test_webdav_login,
};
use crate::state::{AppState, DispatchEffects};
use litboard_net::CancelToken;
use litboard_platform::ClipboardAction;
use litboard_sync::{
    SyncMode, SyncPlan, WebDavTransport,
    ledger_store::remote_key,
};
use litboard_ui::settings_actions::SyncItemMetaView;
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

    /// 从当前 `active_sync_plan` 回填每条冲突项的标题、更新时间与差异字段摘要。
    pub fn hydrate_sync_conflict_meta(&mut self) {
        let Some(plan) = &self.settings_rt.active_sync_plan else { return };
        self.view.sync_dialogs.item_meta = build_sync_item_meta_map(plan);
    }

    /// 分发云同步和导入向导动作。
    pub(crate) fn dispatch_cloud_settings_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::ScanZoteroPreview => self.handle_scan_zotero_preview(fx),
            SettingsAction::ConfirmZoteroImport { import_tags, import_folders, import_notes } => {
                self.handle_confirm_zotero_import(import_tags, import_folders, import_notes, fx);
            }
            SettingsAction::CancelZoteroPreview => self.cancel_zotero_preview(),
            SettingsAction::TestWebDav => self.handle_test_webdav(fx),
            SettingsAction::RunSyncNow => { if self.save_settings_checked(fx) { self.spawn_run_sync(false); } }
            SettingsAction::StopSync => self.handle_stop_sync(fx),
            SettingsAction::InspectRemote => self.handle_inspect_remote(fx),
            SettingsAction::PrepareRemoteRestore => self.handle_prepare_sync_plan(SyncMode::Restore, SyncDialogMode::Restore, fx),
            SettingsAction::PrepareRemoteMerge => self.handle_prepare_sync_plan(SyncMode::Sync, SyncDialogMode::Merge, fx),
            SettingsAction::PrepareRemoteMirror => self.handle_prepare_mirror(fx),
            SettingsAction::SetConflictChoice { conflict_id, use_local } => self.set_conflict_choice(&conflict_id, use_local),
            SettingsAction::SetConflictSkip { conflict_id } => self.set_conflict_skip(&conflict_id),
            SettingsAction::SetAllConflicts { use_local } => self.set_all_conflicts(use_local),
            SettingsAction::ResolveAllUnresolved { use_local } => self.resolve_unresolved_conflicts(use_local),
            SettingsAction::ApplyRemotePlan => self.handle_apply_remote_plan(fx),
            SettingsAction::ExportConflictsJson => self.handle_export_conflicts_json(fx),
            _ => {}
        }
    }

    /// 设置单条冲突为保留本机或采用云端（并清除跳过标记）。
    fn set_conflict_choice(&mut self, conflict_id: &str, use_local: bool) {
        self.view.sync_dialogs.skipped_ids.remove(conflict_id);
        if let Some(item) = self.view.sync_dialogs.conflicts.iter_mut().find(|c| c.conflict_id == conflict_id) {
            item.choice_local = Some(use_local);
        }
    }

    /// 将单条冲突标记为「跳过」（保留双方原状）。
    fn set_conflict_skip(&mut self, conflict_id: &str) {
        if conflict_id == "__litboard_local_empty_reset__" { return; }
        if let Some(item) = self.view.sync_dialogs.conflicts.iter_mut().find(|c| c.conflict_id == conflict_id) {
            item.choice_local = None;
            self.view.sync_dialogs.skipped_ids.insert(conflict_id.to_owned());
        }
    }

    /// 批量将全部冲突项统一设为保留本机或采用云端。
    fn set_all_conflicts(&mut self, use_local: bool) {
        self.view.sync_dialogs.skipped_ids.clear();
        for item in self.view.sync_dialogs.conflicts.iter_mut().filter(|c| c.conflict_id != "__litboard_local_empty_reset__") {
            item.choice_local = Some(use_local);
        }
    }

    /// 仅将未决项设为本机或云端（保留已选与已跳过项）。
    fn resolve_unresolved_conflicts(&mut self, use_local: bool) {
        for item in &mut self.view.sync_dialogs.conflicts {
            if item.conflict_id != "__litboard_local_empty_reset__" && item.choice_local.is_none() && !self.view.sync_dialogs.skipped_ids.contains(&item.conflict_id) {
                item.choice_local = Some(use_local);
            }
        }
    }

    /// 触发 `CancelToken::cancel()` 真中止正在运行的后台同步任务。
    fn handle_stop_sync(&mut self, fx: &mut DispatchEffects) {
        let paused = self.clear_sync_timers();
        let cancelled = self.settings_rt.bg.sync_cancel.as_ref().is_some_and(|token| { token.cancel(); true }) || paused;
        self.view.settings.sync_running = false;
        self.view.settings.remote_status = if cancelled { "已发送中止信号，正在停止同步".into() } else { "当前无运行中的同步任务".into() };
        fx.toast = Some(self.view.settings.remote_status.clone());
    }

    /// 构造当前后台同步上下文（测试桩模式下关闭真实线程休眠）。
    fn make_sync_env(&self) -> Result<crate::settings_webdav::WebDavSyncEnv, String> {
        build_webdav_sync_env(&self.settings, self.credentials.as_ref(), &self.settings_rt.config_dir, self.settings_rt.webdav_override.is_none())
    }

    /// 后台非阻塞测试 WebDAV 登录。
    fn handle_test_webdav(&mut self, fx: &mut DispatchEffects) {
        if !self.can_read_webdav(fx) || !self.save_settings_checked(fx) { return; }
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.webdav_test_status = format!("登录失败：{e}"); return; } };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.webdav_test_status = "正在后台测试 WebDAV 登录…".into();
        self.settings_rt.bg.webdav_read_busy = true;
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::WebDavTest(test_webdav_login(&mut BgTransport::new(override_tr, cancel), &env)));
    }

    /// 按用户意图启动一次手动或周期同步。
    pub(crate) fn spawn_run_sync(&mut self, silent: bool) {
        self.start_run_sync(silent, !silent, false);
    }

    /// 启动同步并冻结续办来源及次数。
    fn start_run_sync(&mut self, silent: bool, manual: bool, retry: bool) {
        if self.settings_rt.bg.sync_revision.is_some() || self.settings_rt.bg.webdav_read_busy {
            if !silent { self.view.settings.remote_status = "已有同步任务正在运行，请稍后重试".into(); }
            return;
        }
        self.settings_rt.bg.last_auto_sync = Instant::now();
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { if !silent { self.view.settings.remote_status = format!("同步失败：{e}"); } return; } };
        if !self.begin_sync(false) { return; }
        self.clear_sync_timers();
        self.settings_rt.bg.sync_target = Some(remote_key(&env.opts));
        self.settings_rt.bg.sync_manual = manual;
        self.settings_rt.bg.sync_retry = retry;
        self.view.settings.sync_running = true;
        self.view.sync_status = "正在后台同步云端…".into();
        if !silent { self.view.settings.remote_status = "正在后台双向同步，可继续使用软件…".into(); }
        let (local, state) = (self.workspace_ref().clone(), self.settings_rt.sync_state.clone());
        let (override_tr, progress, waker) = (self.settings_rt.webdav_override.clone(), Arc::clone(&self.settings_rt.sync_progress), self.settings_rt.bg.waker.clone());
        if let Ok(mut slot) = progress.lock() { *slot = None; }
        let stale = self.guard_sync_snapshot();
        self.settings_rt.bg.spawn(move |cancel| {
            let reader = BgTransport::new(override_tr.clone(), cancel.clone()).with_stale(&stale);
            let writer = BgTransport::new(override_tr, cancel).with_stale(&stale);
            let report = |msg: String| { if let Ok(mut s) = progress.lock() { *s = Some(msg); } crate::agent_commands::wake_cpui(&waker); };
            let res = build_sync_plan_for_run(reader, &env, state, local, SyncMode::Sync, now_millis(), !silent).and_then(|plan| {
                if plan.requires_resolution { return Ok(RunSyncOutcome::NeedsResolution(Box::new(plan))); }
                apply_resolved_sync_plan_with_progress(writer, &env, &plan, &BTreeMap::new(), false, silent, Some(&report)).map(|a| RunSyncOutcome::Applied(Box::new(a)))
            });
            BgJobResult::RunSyncDone { silent, result: res }
        });
    }

    /// 建立本轮快照的独立失效信号。
    fn guard_sync_snapshot(&mut self) -> CancelToken {
        let stale = CancelToken::new();
        self.settings_rt.bg.sync_stale = Some(stale.clone());
        stale
    }

    /// 后台只读查看云端文献库与附件数量。
    fn handle_inspect_remote(&mut self, fx: &mut DispatchEffects) {
        if !self.can_read_webdav(fx) || !self.save_settings_checked(fx) { return; }
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("查看失败：{e}"); return; } };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.remote_status = "正在读取云端内容…".into();
        self.settings_rt.bg.webdav_read_busy = true;
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::RemoteInspect(inspect_remote_summary(BgTransport::new(override_tr, cancel), &env)));
    }

    /// 远端只读任务与同步提交共享限流台账，避免并发覆盖。
    fn can_read_webdav(&self, fx: &mut DispatchEffects) -> bool {
        if self.settings_rt.bg.sync_revision.is_some() || self.settings_rt.bg.webdav_read_busy {
            fx.toast = Some("已有 WebDAV 任务正在运行，请稍后重试".into());
            return false;
        }
        true
    }

    /// 后台生成「对比本机与云端」或「从云端恢复」对照计划。
    fn handle_prepare_sync_plan(&mut self, mode: SyncMode, dialog_mode: SyncDialogMode, fx: &mut DispatchEffects) {
        if !self.save_settings_checked(fx) { return; }
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("生成对照计划失败：{e}"); return; } };
        let (local, state) = (self.workspace_ref().clone(), self.settings_rt.sync_state.clone());
        let override_tr = self.settings_rt.webdav_override.clone();
        if !self.begin_sync(false) { return; }
        self.settings_rt.bg.sync_target = Some(remote_key(&env.opts));
        self.view.sync_dialogs.skipped_ids.clear();
        self.view.sync_dialogs.item_meta.clear();
        self.view.settings.remote_status = "正在后台生成同步对照计划…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::SyncPlanReady {
            mode: dialog_mode,
            result: build_sync_plan_from_remote(BgTransport::new(override_tr, cancel), &env, state, local, mode, now_millis()).map(Box::new),
        });
    }

    /// 校验并异步提交冲突决议。
    fn handle_apply_remote_plan(&mut self, fx: &mut DispatchEffects) {
        if !self.save_settings_checked(fx) { return; }
        if self.view.sync_dialogs.mode == SyncDialogMode::Mirror { self.apply_active_mirror_plan(fx); return; }
        let Some(mut plan) = self.settings_rt.active_sync_plan.as_ref().filter(|_| self.view.sync_dialogs.remote_plan_open).cloned() else { return };
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.sync_dialogs.plan_status = format!("提交失败：{e}"); return; } };
        let key = remote_key(&env.opts);
        if !self.sync_plan_target_matches(&key) { return; }
        let (choices, pending) = match self.prepare_sync_choices(&mut plan, &key) {
            Ok(result) => result,
            Err(e) => { self.view.sync_dialogs.plan_status = e; return; }
        };
        if !self.begin_sync(true) { return; }
        self.settings_rt.bg.sync_deferred_update = Some(pending);
        self.clear_sync_timers();
        self.show_sync_apply_started(fx);
        let (allow_bulk, override_tr) = (self.view.sync_dialogs.allow_bulk_delete, self.settings_rt.webdav_override.clone());
        let (progress, waker) = (Arc::clone(&self.settings_rt.sync_progress), self.settings_rt.bg.waker.clone());
        if let Ok(mut slot) = progress.lock() { *slot = None; }
        let stale = self.guard_sync_snapshot();
        self.settings_rt.bg.spawn(move |cancel| {
            let transport = BgTransport::new(override_tr, cancel).with_stale(&stale);
            let report = |msg: String| { if let Ok(mut s) = progress.lock() { *s = Some(msg); } crate::agent_commands::wake_cpui(&waker); };
            BgJobResult::ApplySyncDone(apply_resolved_sync_plan_with_progress(transport, &env, &plan, &choices, allow_bulk, false, Some(&report)).map(Box::new))
        });
    }

    /// 提示写入后台且跳过项可继续处理。
    fn show_sync_apply_started(&mut self, fx: &mut DispatchEffects) {
        let skipped_n = self.view.sync_dialogs.skipped_ids.len();
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.remote_plan_open = false;
        let msg = if skipped_n > 0 { format!("已转入后台同步（跳过 {skipped_n} 项保留双侧原状）") } else { "已转入后台写入云端，可继续正常使用".into() };
        self.view.sync_dialogs.plan_status = msg.clone();
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = "正在后台写入云端…".into();
        fx.toast = Some(msg);
    }

    /// 远端身份改变后必须重新预览。
    fn sync_plan_target_matches(&mut self, key: &str) -> bool {
        if self.settings_rt.bg.sync_target.as_deref() == Some(key) { return true; }
        self.settings_rt.active_sync_plan = None;
        self.settings_rt.active_mirror_plan = None;
        self.settings_rt.bg.plan_revision = None;
        self.view.sync_dialogs.plan_status = "云端账号或目录已变化，请重新生成对照计划".into();
        false
    }

    /// 导出冲突对照或报告 JSON 到剪贴板。
    fn handle_export_conflicts_json(&mut self, fx: &mut DispatchEffects) {
        let src = if !self.view.sync_dialogs.conflicts.is_empty() { &self.view.sync_dialogs.conflicts } else { &self.view.sync_dialogs.report_items };
        let json = self.settings_rt.active_sync_plan.as_ref().filter(|_| self.view.sync_dialogs.remote_plan_open)
            .map(|plan| crate::settings_webdav::deferred::export_originals(plan, &self.view.sync_dialogs))
            .unwrap_or_else(|| export_conflicts_json(src));
        self.view.sync_dialogs.plan_status = format!("已导出 {} 条冲突记录 JSON", src.len());
        self.view.sync_dialogs.report_status = self.view.sync_dialogs.plan_status.clone();
        fx.clipboard = Some(ClipboardAction::CopyText(json));
        fx.toast = Some("冲突对照 JSON 已复制到剪贴板".into());
    }
}

/// 从 `SyncPlan` 提取每条冲突的标题、本机/云端 `updatedAt` 与差异字段清单。
fn build_sync_item_meta_map(plan: &SyncPlan) -> BTreeMap<String, SyncItemMetaView> {
    let mut out = BTreeMap::new();
    for c in &plan.conflicts {
        let ent = plan.entities.iter().find(|e| e.collection == c.collection && e.id == c.entity_id);
        let title = ent.and_then(|e| e.local.as_ref().or(e.cloud_remote.as_ref()))
            .and_then(|v| v.get("title").or_else(|| v.get("name")).and_then(|s| s.as_str()))
            .unwrap_or(&c.entity_id).to_owned();
        let loc_ts = ent.and_then(|e| e.local.as_ref()).and_then(|v| v.get("updatedAt")).map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let rem_ts = ent.and_then(|e| e.cloud_remote.as_ref()).and_then(|v| v.get("updatedAt")).map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let diff_fields: Vec<String> = plan.conflicts.iter()
            .filter(|x| x.collection == c.collection && x.entity_id == c.entity_id)
            .map(|x| x.field.clone().unwrap_or_else(|| "整条记录".into())).collect();
        out.insert(c.conflict_id.clone(), SyncItemMetaView { title, local_updated_at: loc_ts, remote_updated_at: rem_ts, diff_fields });
    }
    out
}
