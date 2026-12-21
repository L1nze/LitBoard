//! 非阻塞 WebDAV 云同步、三态逐项冲突对照、Zotero 两步向导与 15 分钟自动同步动作分发器。

use crate::actions_library::now_millis;
use crate::app_settings::save_settings_atomic;
use crate::settings_bg::{BgJobResult, RunSyncOutcome};
use crate::settings_ops::{import_zotero_with_options_op, scan_zotero_preview_op};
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
    ConflictChoice, FullSyncCommitResult, SyncError, SyncMode, SyncPlan, WebDavRequest,
    WebDavResponse, WebDavTransport, save_sync_base, save_sync_pins,
};
use litboard_ui::settings_actions::SyncItemMetaView;
use litboard_ui::{SettingsAction, SyncDialogMode};
use std::collections::BTreeMap;
use std::path::PathBuf;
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

    /// 从当前 `active_sync_plan` 回填每条冲突项的标题、更新时间与差异字段摘要。
    pub fn hydrate_sync_conflict_meta(&mut self) {
        let Some(plan) = &self.settings_rt.active_sync_plan else { return };
        self.view.sync_dialogs.item_meta = build_sync_item_meta_map(plan);
    }

    /// 处理云同步、远端三态冲突对照与 Zotero 两步预览向导动作。
    pub(crate) fn dispatch_cloud_settings_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::ScanZoteroPreview => self.handle_scan_zotero_preview(fx),
            SettingsAction::ConfirmZoteroImport { import_tags, import_folders, import_notes } => {
                self.handle_confirm_zotero_import(import_tags, import_folders, import_notes, fx);
            }
            SettingsAction::CancelZoteroPreview => { self.view.settings.zotero_preview = None; }
            SettingsAction::TestWebDav => self.handle_test_webdav(fx),
            SettingsAction::RunSyncNow => { self.save_settings_now(fx); self.spawn_run_sync(false); }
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

    /// 两步向导第 1 步：只读扫描 Zotero 库填充预览卡片。
    fn handle_scan_zotero_preview(&mut self, fx: &mut DispatchEffects) {
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match scan_zotero_preview_op(&dir, self.workspace_ref()) {
            Ok(preview) => {
                let msg = format!("扫描完成：预计新增 {} 篇，重复 {} 篇，附件 {} 份", preview.new_count, preview.dup_count, preview.att_count);
                self.view.settings.zotero_preview = Some(preview);
                self.view.settings.zotero_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => {
                self.view.settings.zotero_preview = None;
                self.view.settings.zotero_status = format!("扫描失败：{err}");
            }
        }
    }

    /// 两步向导第 2 步：按勾选选项确认导入并清空预览卡片。
    fn handle_confirm_zotero_import(&mut self, import_tags: bool, import_folders: bool, import_notes: bool, fx: &mut DispatchEffects) {
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match import_zotero_with_options_op(&dir, self.library.as_mut(), &mut self.memory_ws, import_tags, import_folders, import_notes, now_millis()) {
            Ok(msg) => {
                self.view.settings.zotero_preview = None;
                self.rebuild_projection();
                self.view.settings.zotero_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.zotero_status = format!("导入失败：{err}"); }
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
        if let Some(item) = self.view.sync_dialogs.conflicts.iter_mut().find(|c| c.conflict_id == conflict_id) {
            item.choice_local = None;
            self.view.sync_dialogs.skipped_ids.insert(conflict_id.to_owned());
        }
    }

    /// 批量将全部冲突项统一设为保留本机或采用云端。
    fn set_all_conflicts(&mut self, use_local: bool) {
        self.view.sync_dialogs.skipped_ids.clear();
        for item in &mut self.view.sync_dialogs.conflicts { item.choice_local = Some(use_local); }
    }

    /// 仅将未决项设为本机或云端（保留已选与已跳过项）。
    fn resolve_unresolved_conflicts(&mut self, use_local: bool) {
        for item in &mut self.view.sync_dialogs.conflicts {
            if item.choice_local.is_none() && !self.view.sync_dialogs.skipped_ids.contains(&item.conflict_id) {
                item.choice_local = Some(use_local);
            }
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
        build_webdav_sync_env(&self.settings, self.credentials.as_ref(), &self.settings_rt.config_dir, self.settings_rt.webdav_override.is_none())
    }

    /// 后台非阻塞测试 WebDAV 登录。
    fn handle_test_webdav(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.webdav_test_status = format!("登录失败：{e}"); return; } };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.webdav_test_status = "正在后台测试 WebDAV 登录…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::WebDavTest(test_webdav_login(&mut BgTransport::new(override_tr, cancel), &env)));
    }

    /// 后台非阻塞执行一次双向核对（`silent=true` 用于 15 分钟自动同步）。
    pub(crate) fn spawn_run_sync(&mut self, silent: bool) {
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { if !silent { self.view.settings.remote_status = format!("同步失败：{e}"); } return; } };
        self.view.settings.sync_running = true;
        self.view.sync_status = "正在后台同步云端…".into();
        if !silent { self.view.settings.remote_status = "正在后台双向同步，可继续使用软件…".into(); }
        let (local, base, pins) = (self.workspace_ref().clone(), self.settings_rt.sync_base.clone(), self.settings_rt.sync_pins.clone());
        let override_tr = self.settings_rt.webdav_override.clone();
        self.settings_rt.bg.last_auto_sync = Instant::now();
        self.settings_rt.bg.spawn(move |cancel| {
            let res = build_sync_plan_from_remote(BgTransport::new(override_tr.clone(), cancel.clone()), &env, base, local, pins, SyncMode::Sync, now_millis()).and_then(|plan| {
                if plan.requires_resolution { return Ok(RunSyncOutcome::NeedsResolution(Box::new(plan))); }
                apply_resolved_sync_plan(BgTransport::new(override_tr, cancel), &env, &plan, &BTreeMap::new(), false).map(|a| RunSyncOutcome::Applied(Box::new(a)))
            });
            BgJobResult::RunSyncDone { silent, result: res }
        });
    }

    /// 后台只读查看云端文献库与附件数量。
    fn handle_inspect_remote(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("查看失败：{e}"); return; } };
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.settings.remote_status = "正在读取云端内容…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::RemoteInspect(inspect_remote_summary(BgTransport::new(override_tr, cancel), &env)));
    }

    /// 后台生成「对比本机与云端」或「从云端恢复」对照计划。
    fn handle_prepare_sync_plan(&mut self, mode: SyncMode, dialog_mode: SyncDialogMode, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.settings.remote_status = format!("生成对照计划失败：{e}"); return; } };
        let (local, base, pins) = (self.workspace_ref().clone(), self.settings_rt.sync_base.clone(), self.settings_rt.sync_pins.clone());
        let override_tr = self.settings_rt.webdav_override.clone();
        self.view.sync_dialogs.skipped_ids.clear();
        self.view.sync_dialogs.item_meta.clear();
        self.view.settings.remote_status = "正在后台生成同步对照计划…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::SyncPlanReady {
            mode: dialog_mode,
            result: build_sync_plan_from_remote(BgTransport::new(override_tr, cancel), &env, base, local, pins, mode, now_millis()).map(Box::new),
        });
    }

    /// 后台生成「以本机为准整理云端」计划。
    fn handle_prepare_mirror(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let opts = match build_webdav_options(&self.settings, self.credentials.as_ref()) { Ok(o) => o, Err(e) => { self.view.settings.remote_status = format!("生成整理计划失败：{e}"); return; } };
        let (local, plan_id, override_tr) = (self.workspace_ref().clone(), format!("plan_{}", now_millis()), self.settings_rt.webdav_override.clone());
        self.view.settings.remote_status = "正在后台生成云端整理预览…".into();
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::MirrorPlanReady(build_mirror_plan_from_remote(&mut BgTransport::new(override_tr, cancel), &opts, &local, &plan_id).map(Box::new)));
    }

    /// 后台提交三态对照决议：立即收起弹窗转入无感后台写入，不阻塞前台操作。
    fn handle_apply_remote_plan(&mut self, fx: &mut DispatchEffects) {
        if self.view.sync_dialogs.mode == SyncDialogMode::Mirror { self.apply_active_mirror_plan(fx); return; }
        let Some(plan) = self.settings_rt.active_sync_plan.clone() else { return };
        let env = match self.make_sync_env() { Ok(e) => e, Err(e) => { self.view.sync_dialogs.plan_status = format!("提交失败：{e}"); return; } };
        let mut choices = BTreeMap::new();
        for item in &self.view.sync_dialogs.conflicts {
            if let Some(use_local) = item.choice_local {
                choices.insert(item.conflict_id.clone(), if use_local { ConflictChoice::Local } else { ConflictChoice::Remote });
            } else if self.view.sync_dialogs.skipped_ids.contains(&item.conflict_id) {
                choices.insert(item.conflict_id.clone(), ConflictChoice::Local);
            }
        }
        let (allow_bulk, override_tr) = (self.view.sync_dialogs.allow_bulk_delete, self.settings_rt.webdav_override.clone());
        let skipped_n = self.view.sync_dialogs.skipped_ids.len();
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.remote_plan_open = false;
        let msg = if skipped_n > 0 { format!("已转入后台同步（跳过 {skipped_n} 项保留双侧原状）") } else { "已转入后台写入云端，可继续正常使用".into() };
        self.view.sync_dialogs.plan_status = msg.clone();
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = "正在后台写入云端…".into();
        fx.toast = Some(msg);
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::ApplySyncDone(apply_resolved_sync_plan(BgTransport::new(override_tr, cancel), &env, &plan, &choices, allow_bulk).map(Box::new)));
    }

    /// 后台执行云端整理计划（立即关闭弹窗无感后台执行）。
    fn apply_active_mirror_plan(&mut self, fx: &mut DispatchEffects) {
        let Some(plan) = self.settings_rt.active_mirror_plan.clone() else { return };
        let opts = match build_webdav_options(&self.settings, self.credentials.as_ref()) { Ok(o) => o, Err(e) => { self.view.sync_dialogs.plan_status = format!("整理失败：{e}"); return; } };
        let (local, confirm, archive, override_tr) = (self.workspace_ref().clone(), self.view.sync_dialogs.mirror_confirm, self.view.sync_dialogs.mirror_cleanup, self.settings_rt.webdav_override.clone());
        self.view.settings.sync_running = true;
        self.view.sync_dialogs.remote_plan_open = false;
        self.view.sync_dialogs.plan_status = "已转入后台整理云端…".into();
        self.view.settings.remote_status = "已转入后台整理云端，可继续正常使用…".into();
        self.view.sync_status = "正在后台整理云端…".into();
        fx.toast = Some("已转入后台整理云端".into());
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::ApplyMirrorDone(execute_mirror_plan(&mut BgTransport::new(override_tr, cancel), &opts, &plan, &local, confirm, archive, now_millis())));
    }

    /// 将已应用的同步结果写入本机工作区、持久化基线与 pins，并合并加密便携配置。
    pub(crate) fn commit_applied_sync(&mut self, commit: FullSyncCommitResult, fx: &mut DispatchEffects) {
        if let Some(svc) = &mut self.library { let _ = svc.replace_all(commit.applied.local_workspace.clone()); } else { self.memory_ws = commit.applied.local_workspace.clone(); }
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
        let note = if a.uploaded + a.downloaded + a.failures.len() > 0 { format!("，附件 上传{}/下载{}/失败{}", a.uploaded, a.downloaded, a.failures.len()) } else { String::new() };
        let msg = format!("云同步完成（当前 {} 篇文献{note}）", self.workspace_ref().papers.len());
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

/// 后台线程统一 WebDAV 传输包装：默认走纯 Rust `WebDavClient`，测试走注入桩并检测取消令牌。
struct BgTransport { override_tr: Option<SharedTransport>, client: WebDavClient, cancel: CancelToken }

impl BgTransport {
    /// 构造后台 WebDAV 传输包装器。
    fn new(override_tr: Option<SharedTransport>, cancel: CancelToken) -> Self { Self { override_tr, client: WebDavClient::new(Some(cancel.clone())), cancel } }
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
