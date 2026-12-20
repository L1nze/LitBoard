//! 会话检查点（checkpoint）落盘与崩溃恢复：关键节点同步提交，恢复时绝不自动重放写工具。

use crate::error::AgentError;
use crate::session_store::SessionStore;
use crate::session_types::SessionDocument;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 对话轮次中的四个关键 checkpoint 节点（对齐 `docs/agent.md`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointPhase {
    /// 轮开始（用户消息入账后，发模型前）。
    TurnStart,
    /// 工具执行前（模型返回 `tool_calls` 后）。
    BeforeTool,
    /// 每条工具结果返回后。
    AfterTool,
    /// 本轮收尾（流式结束或停止后）。
    TurnEnd,
}

impl CheckpointPhase {
    /// 返回落盘用的阶段名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TurnStart => "turn_start",
            Self::BeforeTool => "before_tool",
            Self::AfterTool => "after_tool",
            Self::TurnEnd => "turn_end",
        }
    }
}

/// 单次 checkpoint 提交记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointRecord {
    /// 会话 ID。
    pub session_id: String,
    /// 轮次 ID。
    pub turn_id: String,
    /// 检查点阶段。
    pub phase: CheckpointPhase,
    /// 落盘时的消息总数。
    pub message_count: usize,
}

/// 崩溃/重启后的会话恢复诊断报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    /// 清理运行态后的可恢复会话文档。
    pub document: SessionDocument,
    /// 是否检测到上次异常中断（如 `streaming == true` 或存在未完成工具调用）。
    pub was_interrupted: bool,
    /// 上次中断时尚未收到结果的工具调用 ID（只如实报告，绝不自动重放）。
    pub unfinished_tool_call_ids: Vec<String>,
}

/// 检查点管理器：将每步状态同步落盘到 `SessionStore`，落盘失败即 fail-closed 返回错误。
#[derive(Debug, Clone)]
pub struct CheckpointManager {
    store: SessionStore,
}

impl CheckpointManager {
    /// 绑定底层 `SessionStore` 创建检查点管理器。
    pub fn new(store: SessionStore) -> Self {
        Self { store }
    }

    /// 同步提交检查点：设置阶段标记并立即持久化，磁盘出错直接返回错误停止当前轮。
    pub fn commit_checkpoint(
        &self,
        session_id: &str,
        turn_id: &str,
        phase: CheckpointPhase,
        mut doc: SessionDocument,
    ) -> Result<(CheckpointRecord, SessionDocument), AgentError> {
        doc.turn_id = turn_id.to_string();
        doc.checkpoint_phase = phase.as_str().to_string();
        doc.streaming = !matches!(phase, CheckpointPhase::TurnEnd);
        let saved = self.store.commit(session_id, doc)?;
        let record = CheckpointRecord {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            phase,
            message_count: saved.messages.len(),
        };
        Ok((record, saved))
    }

    /// 从磁盘读取会话并执行安全恢复（清除流式脏标，如实列出未完成调用且不自动重放）。
    pub fn load_and_recover(&self, session_id: &str) -> Result<RecoveryReport, AgentError> {
        let doc = self.store.read(session_id)?;
        Ok(recover_session(doc))
    }
}

/// 对已加载的会话文档执行重启恢复分析，绝不自动重放任何写入类工具。
pub fn recover_session(mut doc: SessionDocument) -> RecoveryReport {
    let unfinished = find_unfinished_tool_calls(&doc);
    let was_interrupted = doc.streaming || !unfinished.is_empty();
    doc.streaming = false;
    doc.compact_busy = false;
    RecoveryReport { document: doc, was_interrupted, unfinished_tool_call_ids: unfinished }
}

/// 查找会话中已由助手发出但尚无对应 `role == "tool"` 结果的调用 ID。
fn find_unfinished_tool_calls(doc: &SessionDocument) -> Vec<String> {
    let resolved: HashSet<&str> = doc
        .messages
        .iter()
        .filter(|m| m.role == "tool")
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    let mut unfinished = Vec::new();
    for msg in &doc.messages {
        if msg.role == "assistant" {
            for call in &msg.tool_calls {
                if !resolved.contains(call.id.as_str()) {
                    unfinished.push(call.id.clone());
                }
            }
        }
    }
    unfinished
}
