//! 演示工作区使用独立临时目录与内存凭据。

use super::*;
use crate::synthetic::build_synthetic_workspace;
use litboard_platform::MemoryCredentialStore;
use std::sync::atomic::{AtomicU64, Ordering};

static SYNTH_AGENT_SEQ: AtomicU64 = AtomicU64::new(1);

impl AppState {
    /// 构造演示库，大库跳过全文与调研索引。
    pub fn with_synthetic_count(count: usize) -> Self {
        let credentials: Box<dyn CredentialStore> = Box::new(MemoryCredentialStore::new());
        let ws = build_synthetic_workspace(count);
        let fulltext = (count <= 500).then(|| init_fulltext_store(None, &ws)).flatten().map(|s| Arc::new(SharedFulltextStore::new(s)));
        let research_db = (count <= 500).then(|| init_research_db(None, None, &ws)).flatten();
        let seq = SYNTH_AGENT_SEQ.fetch_add(1, Ordering::Relaxed);
        let demo_root = std::env::temp_dir().join(format!("litboard-agent-demo-{}-{seq}", std::process::id()));
        let view = default_view_state(credentials.backend_name());
        let rt = SettingsRuntime::new(demo_root.clone(), demo_root.clone());
        let mut state = Self::new_inner(
            None, ws, fulltext, research_db, None, None, SessionStore::at_workspace_root(&demo_root),
            credentials, view, rt, IntegrationRuntime::new(None, None),
        );
        if count <= 500 { state.hydrate_settings_from_disk(); state.refresh_agent_panel(None); }
        state.rebuild_projection();
        state.refresh_attachment_local_flags();
        state
    }
}
