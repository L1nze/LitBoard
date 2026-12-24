//! 引文图回归使用的隔离库、会话与真实注册桩。

use litboard_agent::{
    AgentError, ApprovalLedger, PermissionMode, ResearchToolDeps, SessionStore, SharedGraphSlot,
    ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, permissions::ApprovalGrant,
    register_research_tools,
};
use litboard_net::{CancelToken, MockHttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{AuthorEntry, ExtId, LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

struct Temp(PathBuf);
impl Temp {
    /// 创建独立的临时会话和调研库根目录。
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "litboard-graph-tool-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    /// 删除当前测试自己的临时目录。
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Harness {
    _root: Temp,
    pub(super) db: Arc<SharedResearchDb>,
    pub(super) store: SessionStore,
    pub(super) session: String,
    pub(super) session_dir: PathBuf,
    pub(super) registry: ToolRegistry,
    pub(super) cancel: CancelToken,
    pub(super) graph: SharedGraphSlot,
    pub(super) http: MockHttpClient,
}

impl Harness {
    /// 用合成题录初始化临时 SQLite 和会话。
    pub(super) fn new(rows: &[ResearchWork]) -> Self {
        let root = Temp::new();
        let db = Arc::new(SharedResearchDb::open(&root.0.join("research")).unwrap());
        db.with_db_mut(|db| db.upsert_works(rows).unwrap());
        let store = SessionStore::at_workspace_root(&root.0);
        let (entry, _) = store.create("Offline graph test", "offline").unwrap();
        let session_dir = store.sessions_root().join(entry.dir);
        let http = MockHttpClient::default();
        let cancel = CancelToken::new();
        let graph = Arc::new(Mutex::new(None));
        let registry = registry_for(&db, &store, &http, &cancel, &graph);
        Self {
            _root: root,
            db,
            store,
            session: entry.id,
            session_dir,
            registry,
            cancel,
            graph,
            http,
        }
    }

    /// 执行具有真实权限和取消上下文的工具调用。
    pub(super) fn call(
        &self,
        name: &str,
        args: Value,
        mode: PermissionMode,
        ledger: &mut ApprovalLedger,
    ) -> Result<Value, AgentError> {
        let mut ctx = ToolExecutionContext {
            session_id: &self.session,
            turn_id: "turn",
            call_id: "call",
            permission_mode: mode,
            approvals: ledger,
            cancel: &self.cancel,
        };
        match self.registry.execute(name, &args, &mut ctx)? {
            ToolOutcome::ReadOnly(v) => Ok(v),
            _ => panic!("graph must return data or saved attachment receipt"),
        }
    }

    /// 以 Ask 权限模式执行只读图工具。
    pub(super) fn call_ask(
        &self,
        name: &str,
        args: Value,
        ledger: &mut ApprovalLedger,
    ) -> Result<Value, AgentError> {
        self.call(name, args, PermissionMode::Ask, ledger)
    }

    /// 以 Auto 权限模式执行审批附件导出。
    pub(super) fn export(
        &self,
        args: Value,
        ledger: &mut ApprovalLedger,
    ) -> Result<Value, AgentError> {
        self.call("graph_visualize", args, PermissionMode::Auto, ledger)
    }

    /// 签发与测试会话、轮次及工具一致的审批。
    pub(super) fn grant(&self, ledger: &mut ApprovalLedger) {
        ledger.grant(ApprovalGrant {
            session_id: self.session.clone(),
            turn_id: "turn".into(),
            call_id: "call".into(),
            tool_name: "graph_visualize".into(),
        });
    }

    /// 读取当前会话已登记附件数。
    pub(super) fn attachments(&self) -> usize {
        self.store.read(&self.session).unwrap().attachments.len()
    }
}

/// 注入真实注册入口、主库哨兵及可验证的 HTTP 桩。
fn registry_for(
    db: &Arc<SharedResearchDb>,
    store: &SessionStore,
    http: &MockHttpClient,
    cancel: &CancelToken,
    graph: &SharedGraphSlot,
) -> ToolRegistry {
    let mut registry = ToolRegistry::default();
    register_research_tools(
        &mut registry,
        ResearchToolDeps {
            workspace: workspace(),
            fulltext: None,
            research_db: db.clone(),
            http: Arc::new(http.clone()),
            discovery: LiveDiscoveryClient::new(Arc::new(http.clone())),
            graph_slot: graph.clone(),
            session_store: Some(store.clone()),
            web_search: WebSearchConfig {
                enabled: false,
                api_key: String::new(),
                base_url: String::new(),
            },
            cancel: cancel.clone(),
        },
    );
    registry
}

/// 构造独立的主库哨兵，用于检查图工具不读取主库内容。
fn workspace() -> Arc<WorkspaceSnapshot> {
    Arc::new(
        serde_json::from_value(json!({"papers":[{"id":"MAIN99","title":"MAIN LIBRARY SENTINEL"}]}))
            .unwrap(),
    )
}

/// 构造可控制引用边和被引数的合成题录。
pub(super) fn work(id: &str, title: &str, cited: i64, refs: &[&str]) -> ResearchWork {
    ResearchWork {
        id: id.into(),
        title: title.into(),
        year: Some(2024),
        cited_by: cited,
        refs: refs.iter().map(|id| (*id).into()).collect(),
        source_name: "Synthetic venue".into(),
        authors: vec![AuthorEntry {
            name: "Ada Lovelace".into(),
            orcid: None,
        }],
        ..Default::default()
    }
}

/// 构造跨分页种子、别名、重复引用及孤立节点场景。
pub(super) fn fixture() -> Harness {
    let mut rows: Vec<_> = (1..=140)
        .map(|n| work(&format!("W{n}"), &format!("Noise {n}"), 10000 + n, &[]))
        .collect();
    let mut seed = work(
        "W900",
        "Small seed",
        1,
        &["https://openalex.org/W901", "W7777", "W901"],
    );
    seed.doi = "10.1234/seed".into();
    seed.extra_ids.push(ExtId {
        kind: "openalex".into(),
        value: "W950".into(),
    });
    rows.extend([
        seed,
        work("W901", "Referenced", 2, &["W999"]),
        work("W902", "Isolate", 0, &[]),
        work("W999", "External to selection", 3, &["W950"]),
    ]);
    Harness::new(&rows)
}
