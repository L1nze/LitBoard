//! 串行同步任务与本地提交保护。
#![forbid(unsafe_code)]

use crate::settings_webdav::{defer_portable_result, deferred, persist_portable_config, portable_drafts_pending};
use crate::settings_bg::BgJobResult;
use crate::settings_projection::project_settings_view;
use crate::state::{AppState, DispatchEffects};
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{FullSyncCommitResult, PinMap, ledger_store::{SyncState, remote_key, save_sync_state}, save_sync_pins};
use sha2::{Digest, Sha256};

#[path = "sync_read_times.rs"]
mod read_times;

const CONFLICT: &str = "同步冲突：本地文献库已修改，已保留本地编辑，请重新同步";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision([u8; 32], pub(crate) Option<i64>);

impl AppState {
    /// 同时覆盖内存编辑和其他连接的写入。
    pub(crate) fn workspace_revision(&self) -> Result<Revision, String> {
        let version = self.library.as_ref().map(|svc| svc.data_version()).transpose().map_err(|e| e.to_string())?;
        let mut digest = digest_io::IoWrapper(Sha256::new());
        serde_json::to_writer(&mut digest, self.workspace_ref()).map_err(|e| e.to_string())?;
        Ok(Revision(digest.0.finalize().into(), version))
    }

    /// 记录任务版本，拒绝重复提交与过期预览。
    pub(super) fn begin_sync(&mut self, apply: bool) -> bool {
        if self.settings_rt.bg.sync_revision.is_some() || self.settings_rt.bg.webdav_read_busy {
            self.view.settings.remote_status = "已有同步任务正在运行，请稍后重试".into();
            return false;
        }
        self.pause_auto_index(true);
        let rev = match self.checked_sync_revision() {
            Ok(rev) => rev,
            Err(e) => { self.sync_error(e); return false; }
        };
        if apply && self.settings_rt.bg.plan_revision != Some(rev) {
            self.sync_error(CONFLICT.into());
            return false;
        }
        if !apply {
            self.settings_rt.active_sync_plan = None;
            self.settings_rt.active_mirror_plan = None;
            self.settings_rt.bg.plan_revision = None;
            self.view.sync_dialogs.remote_plan_open = false;
        }
        self.settings_rt.bg.sync_revision = Some(rev);
        self.settings_rt.bg.sync_start_commit = self.sync_commit_revision();
        self.settings_rt.bg.sync_manual = true;
        self.settings_rt.bg.sync_retry = false;
        self.settings_rt.bg.sync_stale = None;
        self.settings_rt.bg.sync_deferred_update = None;
        true
    }

    /// 避免在同步前就已过期的本机快照上传。
    fn checked_sync_revision(&self) -> Result<Revision, String> {
        if self.has_unsaved_library_changes() { return Err("文献库有未保存的更改，请先保存再同步".into()); }
        let rev = self.sync_revision().map_err(|e| format!("读取本地版本失败：{e}"))?;
        if let (Some(library), Some(version)) = (&self.library, rev.1) {
            library.verify_sync_base(version).map_err(|e| format!("同步失败：{e}"))?;
        }
        Ok(rev)
    }

    /// 主线程消费同步结果前再次核验版本。
    pub(crate) fn accept_sync_result(&mut self, msg: &BgJobResult, fx: &mut DispatchEffects) -> bool {
        use BgJobResult::*;
        if !matches!(msg, RunSyncDone { .. } | SyncPlanReady { .. } | MirrorPlanReady(_) | ApplySyncDone(_) | ApplyMirrorDone(_)) {
            return true;
        }
        self.settings_rt.bg.last_auto_sync = std::time::Instant::now();
        let expected = self.settings_rt.bg.sync_revision.take();
        if let Ok(mut slot) = self.settings_rt.sync_progress.lock() { *slot = None; }
        let cancelled = self.settings_rt.bg.sync_cancel.take().is_some_and(|c| c.is_cancelled());
        let mirror_written = matches!(msg, ApplyMirrorDone(Ok(_)));
        let stale = self.settings_rt.bg.sync_stale.take().is_some_and(|token| token.is_cancelled());
        self.reject_sync_result(msg, expected, cancelled && !mirror_written, stale, fx)
    }

    /// 拒绝过期回执并按条件重新排队。
    fn reject_sync_result(&mut self, msg: &BgJobResult, expected: Option<Revision>, cancelled: bool, stale: bool, fx: &mut DispatchEffects) -> bool {
        use BgJobResult::*;
        if cancelled && self.housekeeping.pending_install_after_sync {
            self.clear_sync_quiet("云同步已停止，正在准备安装更新…");
            return false;
        }
        let rejection = if cancelled { "同步已取消，请重新同步".into() }
        else if !self.sync_target_current() { "云端账号或目录已变化，请重新同步".into() }
        else {
            match self.sync_revision() {
                Ok(rev) if Some(rev) == expected && !stale => { self.settings_rt.bg.plan_revision = expected; return true; }
                Ok(rev) if expected.is_some_and(|old| old.1 == rev.1)
                    && matches!(msg, RunSyncDone { result, .. } if stale || result.is_ok()) && self.requeue_concurrent_sync() => {
                    self.schedule_sync_resume();
                    if !self.settings_rt.bg.sync_manual { self.clear_sync_quiet("检测到新编辑，稍后自动同步"); return false; }
                    "同步期间已保存新编辑，已重新排队，稍后重新同步".into()
                }
                Ok(_) => CONFLICT.into(),
                Err(e) => format!("校验本地版本失败：{e}"),
            }
        };
        self.sync_error(rejection);
        fx.toast = Some(self.view.sync_status.clone());
        false
    }

    /// 静默收尾同步状态，不写入错误通知。
    fn clear_sync_quiet(&mut self, msg: &str) {
        self.settings_rt.active_sync_plan = None;
        self.settings_rt.active_mirror_plan = None;
        self.view.settings.sync_running = false;
        self.view.sync_dialogs.remote_plan_open = false;
        self.view.settings.remote_status = msg.to_owned();
        self.view.sync_status = msg.to_owned();
    }

    /// 同步失败时清除过期计划并提示用户。
    fn sync_error(&mut self, msg: String) {
        self.settings_rt.active_sync_plan = None;
        self.settings_rt.active_mirror_plan = None;
        self.view.settings.sync_running = false;
        self.view.sync_dialogs.remote_plan_open = false;
        self.view.sync_dialogs.plan_status = msg.clone();
        self.view.settings.remote_status = msg.clone();
        self.view.sync_status = msg.clone();
        self.push_issue("error", msg);
    }

    /// 先写本机库，全部持久化后推进基线。
    fn persist_sync(&mut self, commit: FullSyncCommitResult) -> Result<usize, String> {
        let mut applied = commit.applied;
        read_times::retain_latest(self.workspace_ref(), &mut applied.local_workspace);
        let version = self.settings_rt.bg.plan_revision.and_then(|revision| revision.1);
        let changed = !same_catalog(self.workspace_ref(), &applied.local_workspace);
        if let Some(svc) = &mut self.library {
            let version = version.ok_or("缺少同步前的本地数据库版本")?;
            if !changed {
                svc.verify_sync_base(version).map_err(|e| e.to_string())?;
            } else {
                svc.replace_all_if_unchanged(applied.local_workspace, version)
                    .map_err(|e| format!("本地数据库写入失败：{e}"))?;
            }
        } else if changed {
            self.memory_ws = applied.local_workspace;
        }
        self.suppress_sync_writeback_echo();
        if changed { self.rebuild_projection(); }
        if let Some(merged) = commit.portable_merged {
            self.persist_sync_config(&merged)?;
        }
        let pending = self.persist_deferred_sync(&applied.pins)?;
        self.save_bound_sync_state(applied.cloud_workspace, applied.pins)?;
        self.suppress_sync_writeback_echo();
        Ok(pending)
    }

    /// 写回后推进观察版本并清除非手动防抖。
    pub(crate) fn suppress_sync_writeback_echo(&mut self) {
        self.acknowledge_sync_edits();
        if self.settings_rt.bg.sync_edit.as_ref().is_some_and(|(_, _, manual, _)| !manual) {
            self.settings_rt.bg.sync_edit = None;
        }
    }

    /// 基线推进前持久化暂存的双侧原文。
    fn persist_deferred_sync(&mut self, pins: &PinMap) -> Result<usize, String> {
        let dir = &self.settings_rt.config_dir;
        let key = self.settings_rt.bg.sync_target.as_deref().ok_or("缺少同步远端身份")?;
        let pending = match self.settings_rt.bg.sync_deferred_update.take() {
            Some(pending) => pending,
            None => deferred::load(dir, key).map_err(|e| e.to_string())?,
        };
        deferred::save(dir, key, pending, pins)
    }

    /// 应用便携配置并刷新服务运行时。
    fn persist_sync_config(&mut self, merged: &litboard_sync::PortableConfigPayload) -> Result<(), String> {
        if portable_drafts_pending(&self.view.settings) {
            return defer_portable_result(&self.settings_rt.config_dir, &mut self.settings, merged, "同步期间存在未保存的便携输入，请保存后重新同步");
        }
        persist_portable_config(&self.settings_rt.config_dir, &mut self.settings, self.credentials.as_ref(), merged)?;
        self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime_quiet();
        self.invalidate_reader_translations();
        Ok(())
    }

    /// 当前任务的远端身份须与保存设置一致。
    fn sync_target_current(&self) -> bool {
        super::build_webdav_options(&self.settings, self.credentials.as_ref()).ok()
            .is_some_and(|opts| self.settings_rt.bg.sync_target.as_deref() == Some(&remote_key(&opts)))
    }

    /// 同源基线与保留表在本机提交后更新。
    pub(crate) fn save_bound_sync_state(&mut self, workspace: WorkspaceSnapshot, pins: PinMap) -> Result<(), String> {
        let dir = &self.settings_rt.config_dir;
        let remote_key = self.settings_rt.bg.sync_target.clone().ok_or("缺少同步远端身份")?;
        let state = SyncState { remote_key, workspace, pins, restored: false };
        save_sync_pins(dir, &state.pins).map_err(|e| format!("保留表写入失败：{e}"))?;
        save_sync_state(dir, &state).map_err(|e| format!("基线写入失败：{e}"))?;
        self.settings_rt.sync_state = Some(state);
        Ok(())
    }

    /// 恢复前持久化失效标记并废弃现有预览。
    pub(crate) fn invalidate_sync_for_restore(&mut self) -> Result<(), String> {
        let dir = &self.settings_rt.config_dir;
        litboard_sync::ledger_store::invalidate_sync_state(dir).map_err(|e| e.to_string())?;
        self.settings_rt.sync_state = litboard_sync::ledger_store::load_sync_state(dir);
        self.settings_rt.active_sync_plan = None;
        self.settings_rt.active_mirror_plan = None;
        self.settings_rt.bg.plan_revision = None;
        self.settings_rt.bg.sync_target = None;
        self.settings_rt.bg.sync_resume = None;
        self.view.sync_dialogs.resume_pending = false;
        self.settings_rt.bg.sync_edit = None;
        self.acknowledge_sync_edits();
        self.view.sync_dialogs.remote_plan_open = false;
        Ok(())
    }

    /// 持久化已核实的镜像登记及云端基线。
    pub(crate) fn persist_mirror(&mut self, result: &mut litboard_sync::MirrorApplyResult) -> Result<(), String> {
        read_times::retain_latest(self.workspace_ref(), &mut result.local_workspace);
        let changed = !same_catalog(self.workspace_ref(), &result.local_workspace);
        let version = self.settings_rt.bg.plan_revision.and_then(|revision| revision.1);
        if let Some(svc) = &mut self.library {
            let version = version.ok_or("缺少整理前的本地数据库版本")?;
            if changed {
                svc.replace_all_if_unchanged(result.local_workspace.clone(), version).map_err(|e| e.to_string())?;
            } else {
                svc.verify_sync_base(version).map_err(|e| e.to_string())?;
            }
        } else if changed { self.memory_ws = result.local_workspace.clone(); }
        self.suppress_sync_writeback_echo();
        if changed { self.rebuild_projection(); }
        self.save_bound_sync_state(result.cloud_workspace.clone(), Default::default())?;
        self.suppress_sync_writeback_echo();
        Ok(())
    }

    /// 提交成功后显示同步统计。
    pub(crate) fn commit_applied_sync(&mut self, commit: FullSyncCommitResult, fx: &mut DispatchEffects) {
        let a = &commit.assets;
        let note = if a.uploaded + a.downloaded + a.failures.len() > 0 {
            format!("，附件 上传{}/下载{}/失败{}", a.uploaded, a.downloaded, a.failures.len())
        } else { String::new() };
        match self.persist_sync(commit) {
            Err(e) => self.sync_error(format!("同步失败：{e}，请重新同步")),
            Ok(pending) => {
                let pending = if pending > 0 { format!("，待处理冲突 {pending} 项，可在云同步设置中继续处理") } else { String::new() };
                let msg = format!("云同步完成（当前 {} 篇文献{note}{pending}）", self.workspace_ref().papers.len());
                self.view.settings.remote_status = msg.clone();
                self.view.sync_status = msg;
            }
        }
        fx.toast = Some(self.view.sync_status.clone());
    }
}

/// 忽略传输层排序，逐项比较完整内容及本地路径。
fn same_catalog(a: &WorkspaceSnapshot, b: &WorkspaceSnapshot) -> bool {
    a.tag_colors == b.tag_colors
        && same_rows(&a.papers, &b.papers, |p| p.id.as_str())
        && same_rows(&a.folders, &b.folders, |f| &f.id)
        && same_rows(&a.notes, &b.notes, |n| &n.id)
        && same_rows(&a.saved_searches, &b.saved_searches, |s| &s.id)
        && same_rows(&a.tag_color_records, &b.tag_color_records, |r| &r.tag)
}

/// 列表顺序不同时才建立按标识查找的临时表。
fn same_rows<T: PartialEq>(a: &[T], b: &[T], key: fn(&T) -> &str) -> bool {
    if a.len() != b.len() { return false; }
    if a == b { return true; }
    let mut by_id: std::collections::HashMap<_, _> = a.iter().map(|row| (key(row), row)).collect();
    by_id.len() == a.len() && b.iter().all(|row| by_id.remove(key(row)) == Some(row))
}

/// 字段与附件次序仍然需要逐项审核。
#[test]
fn identity_comparison_only_ignores_collection_order() {
    let mut original = crate::build_synthetic_workspace(5);
    let mut next = original.clone();
    next.papers.reverse();
    assert!(same_catalog(&original, &next));
    original.papers[0].last_read_at = Some(987654);
    assert!(!same_catalog(&original, &next));
}
