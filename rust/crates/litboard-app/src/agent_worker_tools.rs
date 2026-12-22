//! 为后台助手提供宿主目录和调研工具依赖。

use crate::AppState;
use litboard_agent::file_tools::FileToolRoots;
use litboard_agent::{
    ResearchToolDeps, SessionStore, SharedGraphSlot, ToolDefinition, ToolRegistry,
    WebSearchConfig, register_research_tools, research_tool_definitions,
};
use litboard_model::WorkspaceSnapshot;
use litboard_net::{CancelToken, HttpClient, LiveHttpClient};
use litboard_research::{LiveDiscoveryClient, SharedResearchDb};
use litboard_search::SharedFulltextStore;
use std::sync::Arc;

/// 收集需审批的宿主管理目录。
pub(super) fn file_roots(state: &AppState, store: &SessionStore) -> FileToolRoots {
    let protected = state.config_dir.iter().chain(state.library_dir.iter())
        .map(|p| p.as_path()).chain(std::iter::once(store.sessions_root()))
        .flat_map(|p| std::iter::once(p.to_owned()).chain(std::fs::canonicalize(p).ok())).collect();
    FileToolRoots { protected, ..Default::default() }
}

/// 将调研工具和模型声明一起注册。
#[allow(clippy::too_many_arguments)]
pub(super) fn register_research(
    registry: &mut ToolRegistry, definitions: &mut Vec<ToolDefinition>,
    workspace: Arc<WorkspaceSnapshot>, fulltext: Option<Arc<SharedFulltextStore>>,
    research_db: Arc<SharedResearchDb>, graph: &SharedGraphSlot, store: &SessionStore, cancel: &CancelToken,
) {
    let http: Arc<dyn HttpClient> = Arc::new(LiveHttpClient::for_llm());
    register_research_tools(registry, ResearchToolDeps {
        workspace, fulltext, research_db, http: Arc::clone(&http),
        discovery: LiveDiscoveryClient::new(http), graph_slot: Arc::clone(graph),
        session_store: Some(store.clone()), web_search: WebSearchConfig::from_env(),
        cancel: cancel.clone(),
    });
    definitions.extend(research_tool_definitions());
}
