//! LitBoard AI 助手核心：多模型协议与 SSE 累加器、预算重试、会话持久化/分叉、权限与 checkpoint。

#![forbid(unsafe_code)]

pub mod budget;
pub mod checkpoint;
pub mod convert;
pub mod error;
pub mod messages;
pub mod permissions;
pub mod protocol;
pub mod runner;
pub mod session_fork;
pub mod session_fs;
pub mod session_store;
pub mod session_types;
pub mod sse;
mod sse_handlers;
pub mod tools;

pub use budget::{RequestBudget, RetryPolicy, TurnPin, TurnPinStore, estimate_tokens};
pub use checkpoint::{
    CheckpointManager, CheckpointPhase, CheckpointRecord, RecoveryReport, recover_session,
};
pub use convert::{
    ChatMessage, ChatRequest, TokenUsage, ToolCall, ToolDefinition, ToolFunctionCall,
    convert_request_body,
};
pub use error::AgentError;
pub use permissions::{
    ApprovalDecision, ApprovalGrant, ApprovalLedger, PermissionMode, ToolSecurityPolicy,
    strip_reserved_security_keys,
};
pub use protocol::{
    ApiDialect, HeaderInput, build_headers, detect_dialect, embeddings_endpoint_for, endpoint_for,
    is_opencode_host, models_endpoint_for, provider_label,
};
pub use runner::{AgentStreamRunner, ProviderConfig, StreamRunResult};
pub use session_fork::fork_document;
pub use session_store::SessionStore;
pub use session_types::{
    ForkOrigin, SessionAttachment, SessionDocument, SessionIndex, SessionIndexEntry,
    render_session_markdown, sanitize_file_stem, sanitize_session_for_disk, session_dir_name,
    session_title_from,
};
pub use sse::{FinishOutcome, StreamAccumulator, StreamEvent};
pub use tools::{ToolExecutionContext, ToolOutcome, ToolRegistry, ToolSpec};
