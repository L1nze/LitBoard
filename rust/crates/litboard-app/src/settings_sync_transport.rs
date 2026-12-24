//! 后台 WebDAV 传输，支持取消和本机保存后的快照失效。

use super::{SharedTransport, WebDavClient};
use litboard_net::CancelToken;
use litboard_sync::{SyncError, WebDavRequest, WebDavResponse, WebDavTransport};

pub(super) struct BgTransport {
    override_tr: Option<SharedTransport>,
    client: WebDavClient,
    cancel: CancelToken,
    stale: Option<CancelToken>,
}

impl BgTransport {
    /// 构造可取消的 WebDAV 传输。
    pub(super) fn new(override_tr: Option<SharedTransport>, cancel: CancelToken) -> Self {
        Self { override_tr, client: WebDavClient::new(Some(cancel.clone())), cancel, stale: None }
    }

    /// 绑定快照失效信号。
    pub(super) fn with_stale(mut self, token: &CancelToken) -> Self {
        self.stale = Some(token.clone());
        self
    }

    /// 在新请求前拒绝取消或过期的快照。
    fn check_active(&self) -> Result<(), SyncError> {
        if self.cancel.is_cancelled() { return Err(SyncError::Transport("已取消同步请求".into())); }
        if self.stale.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(SyncError::LocalStale("同步期间已保存新的本地编辑".into()));
        }
        Ok(())
    }
}

impl WebDavTransport for BgTransport {
    /// 使用离线桩或真实传输执行同一保护。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.check_active()?;
        let response = if let Some(shared) = &self.override_tr {
            let mut guard = shared.lock().map_err(|_| SyncError::Transport("transport lock poisoned".into()))?;
            self.check_active()?;
            guard.execute(request)
        } else if self.stale.is_some() {
            self.client.execute(request)
        } else {
            return self.client.execute(request);
        }?;
        if self.stale.is_none() || !matches!(response.status, 429 | 503) { self.check_active()?; }
        Ok(response)
    }
}
