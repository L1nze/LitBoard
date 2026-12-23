//! 串行同步任务与本地提交保护。
#![forbid(unsafe_code)]

use crate::app_settings::save_settings_atomic;
use crate::settings_bg::BgJobResult;
use crate::settings_projection::project_settings_view;
use crate::settings_webdav::apply_portable_config_to_app;
use crate::state::{AppState, DispatchEffects};
use litboard_sync::{FullSyncCommitResult, save_sync_base, save_sync_pins};
use sha2::{Digest, Sha256};

const CONFLICT: &str = "同步冲突：本地文献库已修改，已保留本地编辑，请重新同步";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision([u8; 32], Option<i64>);

impl AppState {
    /// 同时覆盖内存编辑和其他连接的写入。
    fn workspace_revision(&self) -> Result<Revision, String> {
        let version = self.library.as_ref().map(|svc| svc.data_version()).transpose().map_err(|e| e.to_string())?;
        let mut digest = digest_io::IoWrapper(Sha256::new());
        serde_json::to_writer(&mut digest, self.workspace_ref()).map_err(|e| e.to_string())?;
        Ok(Revision(digest.0.finalize().into(), version))
    }

    /// 记录任务版本，拒绝重复提交与过期预览。
    pub(super) fn begin_sync(&mut self, apply: bool) -> bool {
        if self.settings_rt.bg.sync_revision.is_some() {
            self.view.settings.remote_status = "已有同步任务正在运行，请稍后重试".into();
            return false;
        }
        let rev = match self.workspace_revision() {
            Ok(rev) => rev,
            Err(e) => { self.sync_error(format!("读取本地版本失败：{e}")); return false; }
        };
        if apply && self.settings_rt.bg.plan_revision != Some(rev) {
            self.sync_error(CONFLICT.into());
            return false;
        }
        if !apply {
            self.settings_rt.active_sync_plan = None;
            self.settings_rt.active_mirror_plan = None;
            self.settings_rt.bg.plan_revision = None;
        }
        self.settings_rt.bg.sync_revision = Some(rev);
        true
    }

    /// 主线程消费同步结果前再次核验版本。
    pub(crate) fn accept_sync_result(&mut self, msg: &BgJobResult, fx: &mut DispatchEffects) -> bool {
        use BgJobResult::*;
        if !matches!(msg, RunSyncDone { .. } | SyncPlanReady { .. } | MirrorPlanReady(_) | ApplySyncDone(_) | ApplyMirrorDone(_)) {
            return true;
        }
        let expected = self.settings_rt.bg.sync_revision.take();
        if self.settings_rt.bg.sync_cancel.take().is_some_and(|c| c.is_cancelled()) {
            self.sync_error("同步已取消，请重新同步".into());
            fx.toast = Some(self.view.sync_status.clone());
            return false;
        }
        match self.workspace_revision() {
            Ok(rev) if Some(rev) == expected => {
                self.settings_rt.bg.plan_revision = expected;
                return true;
            }
            Ok(_) => self.sync_error(CONFLICT.into()),
            Err(e) => self.sync_error(format!("校验本地版本失败：{e}")),
        }
        fx.toast = Some(self.view.sync_status.clone());
        false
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
    fn persist_sync(&mut self, commit: FullSyncCommitResult) -> Result<(), String> {
        let applied = commit.applied;
        if let Some(svc) = &mut self.library {
            svc.replace_all(applied.local_workspace).map_err(|e| format!("本地数据库写入失败：{e}"))?;
        } else {
            self.memory_ws = applied.local_workspace;
        }
        self.rebuild_projection();
        let dir = &self.settings_rt.config_dir;
        if let Some(merged) = commit.portable_merged {
            let mut next = self.settings.clone();
            apply_portable_config_to_app(&mut next, self.credentials.as_ref(), &merged);
            save_settings_atomic(dir, &next)?;
            self.settings = next;
            self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        }
        save_sync_pins(dir, &applied.pins).map_err(|e| format!("保留表写入失败：{e}"))?;
        save_sync_base(dir, &applied.cloud_workspace).map_err(|e| format!("基线写入失败：{e}"))?;
        self.settings_rt.sync_base = Some(applied.cloud_workspace);
        self.settings_rt.sync_pins = applied.pins;
        Ok(())
    }

    /// 提交成功后显示同步统计。
    pub(crate) fn commit_applied_sync(&mut self, commit: FullSyncCommitResult, fx: &mut DispatchEffects) {
        let a = &commit.assets;
        let note = if a.uploaded + a.downloaded + a.failures.len() > 0 {
            format!("，附件 上传{}/下载{}/失败{}", a.uploaded, a.downloaded, a.failures.len())
        } else { String::new() };
        if let Err(e) = self.persist_sync(commit) {
            self.sync_error(format!("同步失败：{e}，请重新同步"));
        } else {
            let msg = format!("云同步完成（当前 {} 篇文献{note}）", self.workspace_ref().papers.len());
            self.view.settings.remote_status = msg.clone();
            self.view.sync_status = msg;
        }
        fx.toast = Some(self.view.sync_status.clone());
    }
}
