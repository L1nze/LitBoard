//! 会话检查点（checkpoint）落盘与崩溃恢复：关键节点同步提交，恢复时绝不自动重放写工具。

use crate::error::AgentError;
use crate::session_store::SessionStore;
use crate::session_types::SessionDocument;
use serde::{Deserialize, Serialize};

#[path = "session_recovery.rs"]
mod recovery;
pub(crate) use recovery::seal_tool_batches;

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
        prepare_checkpoint(&mut doc, turn_id, phase);
        let saved = self.store.commit(session_id, doc)?;
        let record = CheckpointRecord {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            phase,
            message_count: saved.messages.len(),
        };
        Ok((record, saved))
    }

    /// 确认版本后保存应用检查点。
    pub fn commit_checked(&self, expected: &SessionDocument, turn_id: &str, phase: CheckpointPhase, mut next: SessionDocument) -> Result<SessionDocument, AgentError> {
        prepare_checkpoint(&mut next, turn_id, phase);
        self.store.commit_if_unchanged(expected, next)
    }

    /// 从磁盘读取会话并持久化安全恢复结果。
    pub fn load_and_recover(&self, session_id: &str) -> Result<RecoveryReport, AgentError> {
        let doc = self.store.read(session_id)?;
        let preview = recover_session(doc.clone());
        if doc == preview.document { return Ok(preview); }
        let _lock = self.store.try_run_lock(session_id)?;
        self.recover_locked(session_id)
    }

    /// 使用已持有的运行锁完成中断恢复。
    pub fn recover_locked(&self, session_id: &str) -> Result<RecoveryReport, AgentError> {
        let doc = self.store.read(session_id)?;
        let mut report = recover_session(doc.clone());
        if doc != report.document {
            report.document = self.store.commit_if_unchanged(&doc, report.document)?;
        }
        Ok(report)
    }
}

/// 对已加载文档修补中断，不触发工具。
pub fn recover_session(doc: SessionDocument) -> RecoveryReport {
    recovery::recover(doc)
}

/// 填写检查点阶段并封闭终态工具批次。
fn prepare_checkpoint(doc: &mut SessionDocument, turn_id: &str, phase: CheckpointPhase) {
    doc.turn_id = turn_id.to_owned();
    doc.checkpoint_phase = phase.as_str().to_owned();
    doc.streaming = phase != CheckpointPhase::TurnEnd;
    if !doc.streaming {
        seal_tool_batches(&mut doc.messages, "执行未完成或结果未确认，请勿自动重复写入。");
    }
}
