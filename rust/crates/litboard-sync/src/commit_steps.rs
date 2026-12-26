//! 云同步提交的远端核验、对象同步与无变化快速路径。

use super::{AssetLedgerStore, FullSyncCommitParams};
#[path = "commit_fast_path.rs"]
mod fast_path;
use fast_path::{DirtyScope, IncrementalPlan};
#[path = "commit_scope.rs"]
mod scope;
use scope::{active_scope, pending_parents};
use crate::SyncError;
use crate::assets_sync::{AssetSyncContext, AssetSyncReport, sync_workspace_assets, verify_pinned_assets};
use crate::backup::backup_cloud_library;
use crate::envelope::{SyncEnvelope, create_sync_envelope, workspace_content_hash};
use crate::pacer::PacedTransport;
use crate::pins::{apply_pins_to_workspace, inherit_verified_paper_assets, refresh_paper_asset_pins};
use crate::plan_apply::AppliedSyncPlan;
use crate::portable_config::{PortableConfigPayload, sync_portable_config};
use crate::sanitize::{collect_registered_cloud_names, sanitize_cloud_assets};
use crate::webdav::{RemoteLibraryState, WebDavOptions, WebDavTransport, conditional_put,
    ensure_remote_folder_chain, read_remote_library, scoped_asset_versions, verify_remote_library_write};
use litboard_protocol::WorkspaceSnapshot;
use std::collections::{BTreeMap, BTreeSet};

/// 保留已存在目录，先检查计划版本再执行可能写入云端的步骤。
pub(super) fn run_commit_steps<T: WebDavTransport>(
    paced: &mut PacedTransport<T>, p: &FullSyncCommitParams<'_>, applied: &mut AppliedSyncPlan,
    expected_etag: Option<&str>, ledger: &mut AssetLedgerStore, on_progress: Option<&dyn Fn(String)>,
) -> Result<(AssetSyncReport, Option<PortableConfigPayload>, bool), SyncError> {
    let baseline = read_remote_library(paced, p.opts)?;
    if applied.remote_hash.is_empty() || applied.remote_hash != baseline.remote_hash
        || expected_etag.is_some_and(|etag| baseline.etag.as_deref() != Some(etag)) {
        return Err(SyncError::RemoteChanged("云端库已变化，请重新生成同步计划".into()));
    }
    let mut created = BTreeSet::new();
    let assets = dispatch_asset_sync(paced, p, applied, &baseline, ledger, &mut created, on_progress)?;
    if let Some(cb) = on_progress { cb("正在写入云端文献库…".into()); }
    let backed = write_verified_envelope(paced, p, applied, &assets.verified_names, &baseline)?;
    let portable = match p.portable_local {
        Some(local) if !p.password.is_empty() => sync_portable_config(paced, p.opts, p.password, local, &mut created)?,
        _ => None,
    };
    Ok((assets, portable, backed))
}

/// 按增量脏集计划分派全跳过、局部脏集核验或全量附件同步。
fn dispatch_asset_sync<T: WebDavTransport>(
    paced: &mut PacedTransport<T>, p: &FullSyncCommitParams<'_>, applied: &mut AppliedSyncPlan,
    baseline: &RemoteLibraryState, ledger: &mut AssetLedgerStore,
    created: &mut BTreeSet<String>, on_progress: Option<&dyn Fn(String)>,
) -> Result<AssetSyncReport, SyncError> {
    match fast_path::plan_incremental_sync(p, applied, baseline, ledger) {
        IncrementalPlan::SkipAll(fast) => {
            inherit_verified_paper_assets(&mut applied.pins, &applied.local_workspace, &fast.verified_names);
            Ok(fast)
        }
        IncrementalPlan::Partial(dirty) => {
            run_asset_sync(paced, p, applied, baseline, ledger, created, on_progress, Some(&dirty))
        }
        IncrementalPlan::Full => {
            run_asset_sync(paced, p, applied, baseline, ledger, created, on_progress, None)
        }
    }
}

/// 执行目录补建、远端版本收集（全量或增量脏集）与附件双向核验。
#[allow(clippy::too_many_arguments)]
fn run_asset_sync<T: WebDavTransport>(
    paced: &mut PacedTransport<T>, p: &FullSyncCommitParams<'_>, applied: &mut AppliedSyncPlan,
    baseline: &RemoteLibraryState, ledger: &mut AssetLedgerStore,
    created: &mut BTreeSet<String>, on_progress: Option<&dyn Fn(String)>, dirty: Option<&DirtyScope>,
) -> Result<AssetSyncReport, SyncError> {
    if !baseline.exists {
        ensure_remote_folder_chain(paced, p.base_url, p.relative_folder, &p.opts.headers, created)?;
    }
    let remote_workspace = baseline.envelope.to_workspace();
    let pacer_state = Some(paced.shared_pacer_state());
    let mut scoped = match dirty {
        Some(d) => query_remote_versions(paced, p.opts, &d.dirty_candidates, &d.dirty_pending, on_progress)?,
        None => verified_remote_versions(paced, p.opts, applied, on_progress)?,
    };
    let mut ctx = AssetSyncContext {
        opts: p.opts, config_dir: p.config_dir, known_remote: &mut scoped.files,
        known_sizes: Some(&mut scoped.sizes), remote_workspace: Some(&remote_workspace),
        ledger, created_dirs: created, now_ms: p.now_ms, ledger_dirty: 0, pacer_state, on_progress,
        skip_verified: dirty.map(|d| &d.pre_verified),
    };
    sync_verified_assets(paced, applied, &mut ctx)
}

/// 发现未核实附件时保留旧库与本机登记。
fn sync_verified_assets<T: WebDavTransport>(transport: &mut T, applied: &mut AppliedSyncPlan,
    ctx: &mut AssetSyncContext<'_>) -> Result<AssetSyncReport, SyncError> {
    let mut assets = sync_workspace_assets(transport, &mut applied.local_workspace, ctx)?;
    if let Some(failure) = assets.failures.first() {
        return Err(SyncError::Transport(format!("附件核验失败（{} 项）：{}", assets.failures.len(), failure.message)));
    }
    inherit_verified_paper_assets(&mut applied.pins, &applied.local_workspace, &assets.verified_names);
    let pinned = apply_pins_to_workspace(&applied.local_workspace, &applied.pins);
    verify_pinned_assets(transport, &pinned, &applied.pins, ctx, &mut assets)?;
    if !collect_registered_cloud_names(&pinned).is_subset(&assets.verified_names) {
        return Err(SyncError::Transport("仍有未经内容核验的附件登记，已停止同步".into()));
    }
    Ok(assets)
}

/// 获取有效登记和待补目标的本轮版本并上报目录核验进度。
fn verified_remote_versions<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, applied: &AppliedSyncPlan,
    on_progress: Option<&dyn Fn(String)>,
) -> Result<crate::webdav::ScopedVersions, SyncError> {
    let mut candidates = collect_registered_cloud_names(&applied.local_workspace);
    candidates.extend(collect_registered_cloud_names(&applied.cloud_workspace));
    query_remote_versions(transport, opts, &candidates, &pending_parents(&applied.local_workspace), on_progress)
}

/// 按给定候选集合与待补父目录探测远端版本并上报进度。
fn query_remote_versions<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, candidates: &BTreeSet<String>,
    pending: &BTreeMap<String, usize>, on_progress: Option<&dyn Fn(String)>,
) -> Result<crate::webdav::ScopedVersions, SyncError> {
    let dir_progress = |done: usize, total: usize| {
        if let Some(cb) = on_progress && total > 1 {
            cb(format!("正在核验云端附件目录（{done}/{total}）…"));
        }
    };
    scoped_asset_versions(transport, opts, candidates, pending, Some(&dir_progress))
}

/// 仅内容实际变化时备份和写入，稳态仍执行无缓存核读。
fn write_verified_envelope<T: WebDavTransport>(
    paced: &mut PacedTransport<T>, p: &FullSyncCommitParams<'_>, applied: &mut AppliedSyncPlan,
    verified_names: &BTreeSet<String>, baseline: &RemoteLibraryState,
) -> Result<bool, SyncError> {
    let pinned = apply_pins_to_workspace(&applied.local_workspace, &applied.pins);
    let sanitized = sanitize_cloud_assets(&pinned, verified_names, Some(&BTreeSet::new()), Some(&active_scope(&pinned)));
    let env = create_sync_envelope(&sanitized.workspace);
    let unchanged = baseline.exists && same_envelope(&env, &baseline.envelope);
    let backed = if unchanged {
        assert_current_remote(paced, p.opts, baseline)?;
        false
    } else {
        commit_changed_envelope(paced, p, &sanitized.workspace, &env, baseline)?
    };
    refresh_paper_asset_pins(&mut applied.pins, &applied.local_workspace, &sanitized.workspace);
    applied.cloud_workspace = sanitized.workspace;
    applied.envelope = env;
    Ok(backed)
}

/// 比较同步版本、工作区内容及阅读时间是否一致。
fn same_envelope(left: &SyncEnvelope, right: &SyncEnvelope) -> bool {
    left.sync_version == right.sync_version
        && workspace_content_hash(&left.to_workspace()) == workspace_content_hash(&right.to_workspace())
        && last_reads(&left.papers) == last_reads(&right.papers)
}

/// 按文献标识收集最后阅读时间用于同步核对。
fn last_reads(papers: &[litboard_protocol::PaperSnapshot]) -> BTreeMap<&str, Option<i64>> {
    papers.iter().map(|p| (p.id.as_str(), p.last_read_at)).collect()
}

/// 无缓存回读云端库并核验版本及内容仍与基线一致。
fn assert_current_remote<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, baseline: &RemoteLibraryState) -> Result<(), SyncError> {
    let mut fresh_opts = opts.clone();
    fresh_opts.headers.insert("Cache-Control".into(), "no-cache".into());
    let current = read_remote_library(transport, &fresh_opts)?;
    if current.exists != baseline.exists || current.etag != baseline.etag || !same_envelope(&current.envelope, &baseline.envelope) {
        return Err(SyncError::RemoteChanged("同步期间云端库已变化，请重新同步".into()));
    }
    Ok(())
}

/// 提交改变的信封前备份现有库，并执行条件写及回读校验。
fn commit_changed_envelope<T: WebDavTransport>(paced: &mut PacedTransport<T>, p: &FullSyncCommitParams<'_>,
    workspace: &WorkspaceSnapshot, env: &SyncEnvelope, baseline: &RemoteLibraryState) -> Result<bool, SyncError> {
    if baseline.exists {
        let stamp = format!("{:016}", p.now_ms);
        backup_cloud_library(paced, p.opts, baseline, &p.config_dir.join("sync-history"), &stamp)?;
        if baseline.etag.is_none() { assert_current_remote(paced, p.opts, baseline)?; }
    }
    let payload = serde_json::to_vec(env).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    conditional_put(paced, &p.opts.file_url, payload, &p.opts.headers, baseline.etag.as_deref(), !baseline.exists)?;
    verify_remote_library_write(paced, p.opts, workspace)?;
    Ok(baseline.exists)
}
