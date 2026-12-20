//! 阶段 0 的命令、事件、错误码、取消语义与工作区快照 DTO。

#![forbid(unsafe_code)]

pub mod snapshot;
mod snapshot_entities;

use litboard_types::{RequestId, TaskId};
use serde::{Deserialize, Serialize};

pub use snapshot::{CreatorSnapshot, JournalRankSnapshot, PaperSnapshot, WorkspaceSnapshot};
pub use snapshot_entities::{
    AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, FolderSnapshot,
    NoteAssetSnapshot, NoteSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    TextAnchorSnapshot,
};

/// 当前内部协议版本。
pub const PROTOCOL_VERSION: u16 = 1;

/// 请求或事件携带的过渡载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JsonPayload(String);

impl JsonPayload {
    /// 保存一段待迁移的 JSON 文本。
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// 返回原始 JSON 文本。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 跨层协议统一错误码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProtocolErrorCode {
    /// 协议版本不兼容。
    UnsupportedVersion,
    /// 请求参数或载荷非法。
    InvalidPayload,
    /// 目标资源不存在。
    NotFound,
    /// 并发保存或同步冲突。
    Conflict,
    /// 请求已被主动取消。
    Cancelled,
    /// 数据库损坏（fail-closed）。
    DbCorrupt,
    /// 未分类内部错误。
    Internal,
}

/// 跨层协议错误载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolError {
    /// 结构化错误码。
    pub code: ProtocolErrorCode,
    /// 面向调用方的可读错误描述。
    pub message: String,
    /// 可选关联请求标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<RequestId>,
}

impl ProtocolError {
    /// 创建协议错误。
    pub fn new(code: ProtocolErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), request_id: None }
    }
}

/// 请求或后台任务的取消指令。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelCommand {
    /// 协议版本。
    pub protocol_version: u16,
    /// 待取消的请求标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<RequestId>,
    /// 待取消的后台任务标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
}

impl CancelCommand {
    /// 按请求标识创建取消指令。
    pub fn for_request(request_id: RequestId) -> Self {
        Self { protocol_version: PROTOCOL_VERSION, request_id: Some(request_id), task_id: None }
    }

    /// 按任务标识创建取消指令。
    pub fn for_task(task_id: TaskId) -> Self {
        Self { protocol_version: PROTOCOL_VERSION, request_id: None, task_id: Some(task_id) }
    }
}

/// 阶段 0 的命令信封，channel 保留旧 IPC 名称。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandEnvelope {
    /// 协议版本。
    pub protocol_version: u16,
    /// 请求身份。
    pub request_id: RequestId,
    /// 旧 IPC channel 或未来的领域命令名。
    pub channel: String,
    /// 阶段 0 的 JSON 过渡载荷。
    pub payload: JsonPayload,
}

impl CommandEnvelope {
    /// 创建当前版本的命令信封。
    pub fn new(request_id: RequestId, channel: impl Into<String>, payload: JsonPayload) -> Self {
        Self { protocol_version: PROTOCOL_VERSION, request_id, channel: channel.into(), payload }
    }
}

/// 推送给 UI 的事件信封。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    /// 协议版本。
    pub protocol_version: u16,
    /// 事件名称。
    pub event: String,
    /// 阶段 0 的 JSON 过渡载荷。
    pub payload: JsonPayload,
}

impl EventEnvelope {
    /// 创建当前版本的事件信封。
    pub fn new(event: impl Into<String>, payload: JsonPayload) -> Self {
        Self { protocol_version: PROTOCOL_VERSION, event: event.into(), payload }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelopes_use_current_protocol_version() {
        let request = RequestId::new("r1").expect("request id");
        let command = CommandEnvelope::new(request.clone(), "library:load", JsonPayload::new("{}"));
        let event = EventEnvelope::new("library:externally-updated", JsonPayload::new("{}"));
        let cancel = CancelCommand::for_request(request);
        let err = ProtocolError::new(ProtocolErrorCode::Cancelled, "aborted");
        assert_eq!(command.protocol_version, PROTOCOL_VERSION);
        assert_eq!(event.protocol_version, PROTOCOL_VERSION);
        assert_eq!(cancel.protocol_version, PROTOCOL_VERSION);
        assert_eq!(err.code, ProtocolErrorCode::Cancelled);
    }
}
