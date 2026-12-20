//! AI 助手面板与文献编辑表单草稿视图类型定义（从 `state_types.rs` 拆分以保单文件精炼）。

use litboard_types::PaperId;

/// AI 助手历史会话索引项投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSessionSummaryView {
    /// 会话 ID。
    pub id: String,
    /// 会话标题。
    pub title: String,
    /// 消息条数。
    pub msg_count: usize,
    /// 最近更新时间展示。
    pub updated_at: String,
}

/// AI 助手单条消息投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMessageView {
    /// 角色（`user` / `assistant` / `system`）。
    pub role: String,
    /// 正文内容。
    pub content: String,
}

/// AI 助手多模态待发送或已归档附件胶囊投影（图片 / txt / md / pdf）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAttachmentChipView {
    /// 文件名。
    pub name: String,
    /// 类型徽标（`图片` / `文本` / `PDF` / `文件`）。
    pub kind: String,
    /// 可读大小（如 `18 KB`）。
    pub size_label: String,
}

/// AI 助手右侧面板状态。
#[derive(Debug, Clone, Default)]
pub struct AgentPanelState {
    /// 磁盘会话索引列表。
    pub sessions: Vec<AgentSessionSummaryView>,
    /// 当前激活会话 ID。
    pub active_session_id: Option<String>,
    /// 当前会话消息流。
    pub messages: Vec<AgentMessageView>,
    /// 待随下一条消息发送的多模态附件（图片 / txt / md / pdf）。
    pub pending_attachments: Vec<AgentAttachmentChipView>,
    /// 当前会话已落盘到 `SessionStore` 的附件数量。
    pub saved_attachment_count: usize,
    /// 输入框草稿。
    pub draft_input: String,
    /// 权限模式显示标签。
    pub permission_mode: String,
    /// 当前模型标签。
    pub model_name: String,
    /// 是否展开历史会话列表。
    pub history_open: bool,
}

/// 右侧文献详情行内编辑草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditPaperDraft {
    /// 正在编辑的文献 ID。
    pub paper_id: Option<PaperId>,
    /// 标题草稿。
    pub title: String,
    /// 作者草稿（逗号或分号分隔）。
    pub authors: String,
    /// 年份草稿。
    pub year: String,
    /// 期刊或会议草稿。
    pub venue: String,
    /// DOI 草稿。
    pub doi: String,
    /// 标签草稿（逗号分隔）。
    pub tags: String,
    /// 阅读笔记草稿。
    pub notes: String,
}

/// 快速添加/手动录入文献草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddPaperDraft {
    /// DOI / arXiv / 标题快速输入。
    pub quick_input: String,
    /// 标题。
    pub title: String,
    /// 作者。
    pub authors: String,
    /// 年份。
    pub year: String,
    /// 期刊或会议。
    pub venue: String,
    /// DOI。
    pub doi: String,
    /// 是否切为手动完整录入表单。
    pub manual_mode: bool,
}
