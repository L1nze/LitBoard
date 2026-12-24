//! LitBoard AI 助手核心：多模型协议与 SSE 累加器、预算重试、会话持久化/分叉、权限与 checkpoint。

#![forbid(unsafe_code)]

pub mod budget;
pub mod catalog_tools;
pub mod elsevier_tool;
pub mod checkpoint;
pub mod compact;
pub mod convert;
pub mod download_tools;
pub mod error;
pub mod extra_tools;
pub mod file_tools;
pub mod local_tools;
mod local_tools_schema;
pub mod messages;
pub mod permissions;
pub mod plan;
pub mod protocol;
pub mod research_tools;
mod research_tools_ops;
mod research_tools_schema;
pub mod runner;
pub mod runtime;
mod runtime_types;
pub mod session_fork;
pub mod session_fs;
pub mod session_store;
pub mod session_tools;
pub mod session_types;
pub mod sse;
mod sse_handlers;
pub mod tools;

pub use budget::{RequestBudget, RetryPolicy, TurnPin, TurnPinStore, estimate_tokens};
pub use checkpoint::{
    CheckpointManager, CheckpointPhase, CheckpointRecord, RecoveryReport, recover_session,
};
pub use compact::{
    CompactionResult, compact_messages, compact_session_with_archive, estimate_messages_tokens,
};
pub use convert::{
    ChatMessage, ChatRequest, MessageMedia, TokenUsage, ToolCall, ToolDefinition, ToolFunctionCall,
    convert_request_body,
};
pub use download_tools::{DownloadedPdf, fetch_oa_pdf, register_download_tools};
pub use error::AgentError;
pub use extra_tools::WebSearchConfig;
pub use local_tools::{build_local_tool_registry, local_tool_definitions};
pub use permissions::{
    ApprovalDecision, ApprovalGrant, ApprovalLedger, PermissionMode, ToolSecurityPolicy,
    strip_reserved_security_keys,
};
pub use plan::{
    PlanStep, PlanStepStatus, ResearchPlan, SharedPlanState, SharedTranscriptSlot,
    register_plan_tools, tool_alias_map, validate_plan_update,
};
pub use protocol::{
    ApiDialect, HeaderInput, build_headers, detect_dialect, endpoint_for,
    is_opencode_host, models_endpoint_for, provider_label,
};
pub use research_tools::{
    ResearchToolDeps, SharedGraphSlot, register_research_tools, research_tool_definitions,
};
pub use runner::{AgentStreamRunner, ProviderConfig, StreamRunResult};
pub use runtime::{
    AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, AgentTurnOutcome,
    dialect_display_name,
};
pub use session_fork::fork_document;
pub use session_store::SessionStore;
pub use session_tools::register_session_file_tools;
pub use session_types::{
    ForkOrigin, SessionAttachment, SessionDocument, SessionIndex, SessionIndexEntry,
    render_session_markdown, sanitize_file_stem, sanitize_session_for_disk, session_dir_name,
    session_title_from,
};
pub use sse::{FinishOutcome, StreamAccumulator, StreamEvent};
pub use tools::{ToolExecutionContext, ToolOutcome, ToolRegistry, ToolSpec};
