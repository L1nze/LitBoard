//! 演示工作区使用独立临时目录与内存凭据。

use super::*;
use crate::synthetic::build_synthetic_workspace;
use litboard_platform::MemoryCredentialStore;

impl AppState {
    /// 构造演示库，大库跳过全文与调研索引。
    pub fn with_synthetic_count(count: usize) -> Self {
        Self::open_synthetic(count).expect("创建独立演示目录")
    }

    /// 创建只在当前运行中使用的演示工作区。
    pub(crate) fn open_synthetic(count: usize) -> Result<Self, String> {
        let credentials: Box<dyn CredentialStore> = Box::new(MemoryCredentialStore::new());
        let ws = build_synthetic_workspace(count);
        let fulltext = (count <= 500).then(|| init_fulltext_store(None, &ws)).flatten().map(|s| Arc::new(SharedFulltextStore::new(s)));
        let research_db = (count <= 500).then(|| init_research_db(None, None, &ws)).flatten();
        let root = tempfile::Builder::new().prefix("litboard-agent-demo-").tempdir()
            .map_err(|error| format!("无法创建演示临时目录：{error}"))?;
        let demo_root = root.path();
        let view = default_view_state(credentials.backend_name());
        let rt = SettingsRuntime::new(demo_root.to_path_buf(), demo_root.to_path_buf());
        let mut state = Self::new_inner(
            None, ws, fulltext, research_db, None, None, SessionStore::at_workspace_root(demo_root),
            credentials, view, rt, IntegrationRuntime::new(None, None),
        );
        state._demo_root = Some(root);
        if count <= 500 { state.hydrate_settings_from_disk(); state.refresh_agent_panel(None); }
        state.rebuild_projection();
        state.refresh_attachment_local_flags();
        Ok(state)
    }
}
