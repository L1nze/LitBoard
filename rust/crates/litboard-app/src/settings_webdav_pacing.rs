//! 同步任务使用同一远端身份的持久化节流窗口。

use super::WebDavSyncEnv;
use litboard_sync::{PacedTransport, SyncError, WebDavPacer, WebDavTransport,
    get_folder_pacer_state, save_asset_ledger, set_folder_pacer_state, unix_now_ms};
use litboard_sync::ledger_store::{assert_remote_not_rate_limited, load_remote_ledger, persist_remote_pause};

/// 同步、预览及整理共用同源请求预算。
pub(super) fn with_paced_webdav<T: WebDavTransport, R>(transport: T, env: &WebDavSyncEnv,
    task: impl FnOnce(&mut PacedTransport<T>) -> Result<R, SyncError>) -> Result<R, String> {
    assert_remote_not_rate_limited(&env.config_dir, &env.opts, unix_now_ms()).map_err(|e| e.to_string())?;
    let mut ledger = load_remote_ledger(&env.config_dir, &env.opts);
    let mut paced = PacedTransport::new(transport, WebDavPacer::new(env.opts.pacing, get_folder_pacer_state(&ledger, &env.opts.folder_url)))
        .with_sleep_enabled(env.sleep_enabled);
    let res = task(&mut paced);
    set_folder_pacer_state(&mut ledger, &env.opts.folder_url, paced.pacer_state());
    let _ = save_asset_ledger(&env.config_dir, &ledger);
    handle_sync_err(res, env)
}

/// 持久化同源限流暂停并返回错误文本。
pub(super) fn handle_sync_err<T>(res: Result<T, SyncError>, env: &WebDavSyncEnv) -> Result<T, String> {
    if let Err(SyncError::RateLimited(ref pause)) = res {
        persist_remote_pause(&env.config_dir, &env.opts, pause);
    }
    res.map_err(|e| e.to_string())
}
