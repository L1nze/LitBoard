//! AI 助手面板纯视图状态与扩展意图动作定义（供 `ai_panel.rs` 与 `litboard-app` 共享）。

use std::collections::BTreeSet;

/// AI 助手扩展交互动作（挂载于 `UiAction::Agent`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAction {
    /// 立即停止当前流式生成（触发 `CancelToken`）。
    StopGeneration,
    /// 手动压缩当前会话上下文（原文保留至历史存档）。
    CompactContext,
    /// 批准当前待审批的写入类工具调用。
    ApproveToolCall(String),
    /// 拒绝当前待审批的写入类工具调用。
    DenyToolCall(String),
    /// 切换到指定下标的服务商与模型预设。
    SelectProviderPreset(usize),
    /// 应用快捷配置的自定义服务商端点、模型与 API Key。
    ApplyQuickProviderConfig {
        /// 服务端点 Base URL。
        base_url: String,
        /// 目标模型名。
        model: String,
        /// API Key（本地 Ollama 可留空）。
        api_key: String,
    },
    /// 循环切换推理强度（默认 / 低 / 中 / 高）。
    CycleReasoningEffort,
    /// 批量删除指定历史会话 ID 列表。
    DeleteSessions(Vec<String>),
    /// 行内重命名指定历史会话标题。
    RenameSession {
        /// 目标会话 ID。
        session_id: String,
        /// 新会话标题。
        new_title: String,
    },
    /// 完整分叉指定历史会话（保留全部工具调用配对）。
    ForkSession(String),
    /// 从当前会话指定消息下标分叉创建新会话。
    ForkSessionAt(usize),
    /// 生成中向 Steering 队列追加补充要求（当前轮结束后自动接续发送）。
    EnqueueSteering(String),
    /// 移除指定下标的排队补充要求。
    RemoveSteering(usize),
    /// 清空全部排队补充要求。
    ClearSteering,
    /// 打开纯 Rust 三栏引文网络视图（若尚无图则基于当前库构建）。
    OpenCitationGraph,
    /// 将引文网络中的指定调研文献一键收入正式主文献库。
    CollectGraphWork(String),
}

/// 模型推理强度选项（对齐 Electron 发布版 `默认 / 低 / 中 / 高`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AgentReasoningEffort {
    /// 不显式下发推理强度参数（沿用模型默认）。
    #[default]
    Default,
    /// 低推理强度（`low`）。
    Low,
    /// 中等推理强度（`medium`）。
    Medium,
    /// 高推理强度（`high`）。
    High,
}

impl AgentReasoningEffort {
    /// 返回界面展示中文标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "默认",
            Self::Low => "低",
            Self::Medium => "中",
            Self::High => "高",
        }
    }

    /// 转换为协议请求体 `reasoning_effort` 字段值。
    pub fn api_value(self) -> Option<String> {
        match self {
            Self::Default => None,
            Self::Low => Some("low".into()),
            Self::Medium => Some("medium".into()),
            Self::High => Some("high".into()),
        }
    }

    /// 循环切换到下一档推理强度。
    pub const fn next(self) -> Self {
        match self {
            Self::Default => Self::Low,
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Default,
        }
    }
}

/// 可选的服务商与模型预设展示项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProviderPresetView {
    /// 服务商与模型展示名（如 `OpenAI · gpt-4o-mini`）。
    pub label: String,
    /// 服务商展示短名。
    pub provider_name: String,
    /// 端点基础 URL。
    pub base_url: String,
    /// 模型标识。
    pub model: String,
    /// 是否需要配置 API Key（本机 Ollama 为 `false`）。
    pub requires_key: bool,
}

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

/// 单条工具调用折叠卡片投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentToolCallView {
    /// 工具调用唯一 ID。
    pub id: String,
    /// 工具名称。
    pub name: String,
    /// 原始调用参数摘要。
    pub args: String,
    /// 执行完成后的结果摘要。
    pub summary: String,
    /// 是否已完成执行。
    pub finished: bool,
}

/// 待用户审批的敏感/写入工具调用卡片投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentApprovalView {
    /// 工具调用 ID。
    pub id: String,
    /// 待审批工具名。
    pub tool: String,
    /// 操作摘要与安全说明。
    pub summary: String,
}

/// AI 助手单条消息投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMessageView {
    /// 角色（`user` / `assistant` / `system` / `error`）。
    pub role: String,
    /// 正文内容。
    pub content: String,
    /// 可选思考推理内容。
    pub reasoning: Option<String>,
    /// 本条消息附带的工具调用卡片列表。
    pub tool_calls: Vec<AgentToolCallView>,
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

/// 调研任务计划单步视图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPlanStepView {
    /// 步骤短标识。
    pub id: String,
    /// 步骤描述。
    pub content: String,
    /// 状态标签（`pending` / `in_progress` / `completed` / `blocked`）。
    pub status: String,
    /// 支撑完成的工具证据短别名列表（如 `c1`）。
    pub evidence_ids: Vec<String>,
    /// 可选简短备注。
    pub note: String,
}

/// 调研任务计划进度条视图。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentPlanView {
    /// 调研总目标。
    pub goal: String,
    /// 有序步骤清单。
    pub steps: Vec<AgentPlanStepView>,
}

/// AI 面板内嵌的最新引文图摘要卡。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentGraphSummaryView {
    /// 节点总数。
    pub node_count: usize,
    /// 引用边数。
    pub edge_count: usize,
    /// 引文社区数。
    pub community_count: usize,
    /// 关键桥文献标题摘要。
    pub key_bridges: Vec<String>,
}

/// AI 助手右侧面板完整视图状态。
#[derive(Debug, Clone, Default)]
pub struct AgentPanelState {
    /// 磁盘会话索引列表。
    pub sessions: Vec<AgentSessionSummaryView>,
    /// 当前激活会话 ID。
    pub active_session_id: Option<String>,
    /// 当前会话历史消息流。
    pub messages: Vec<AgentMessageView>,
    /// 待随下一条消息发送的多模态附件。
    pub pending_attachments: Vec<AgentAttachmentChipView>,
    /// 当前会话已落盘到 `SessionStore` 的附件数量。
    pub saved_attachment_count: usize,
    /// 输入框草稿。
    pub draft_input: String,
    /// 权限模式显示标签。
    pub permission_mode: String,
    /// 当前服务商标签。
    pub provider_label: String,
    /// 当前模型标签。
    pub model_name: String,
    /// 内置可选服务商与模型预设列表。
    pub provider_presets: Vec<AgentProviderPresetView>,
    /// 当前选中的预设下标。
    pub active_preset_index: usize,
    /// 是否展开服务商/模型快捷切换面板。
    pub provider_picker_open: bool,
    /// 快捷配置面板 Base URL 输入草稿。
    pub quick_base_url: String,
    /// 快捷配置面板模型名输入草稿。
    pub quick_model: String,
    /// 快捷配置面板 API Key 输入草稿。
    pub quick_api_key: String,
    /// 当前服务商是否已完成有效密钥配置（或本地模型免密钥）。
    pub api_key_configured: bool,
    /// 当前推理强度档位。
    pub reasoning_effort: AgentReasoningEffort,
    /// 是否正处于后台流式生成中。
    pub is_streaming: bool,
    /// 流式生成中的实时正文缓冲。
    pub streaming_text: String,
    /// 流式生成中的实时推理过程缓冲。
    pub streaming_reasoning: String,
    /// 流式生成中的工具调用卡片列表。
    pub streaming_tools: Vec<AgentToolCallView>,
    /// 当前运行状态简短文案（如「正在生成…」「调用工具中」）。
    pub status_text: String,
    /// 当前会话累计输入 Token。
    pub prompt_tokens: u64,
    /// 当前会话累计输出 Token。
    pub completion_tokens: u64,
    /// 当前会话累计总 Token。
    pub total_tokens: u64,
    /// 若写入工具等待确认，则持有待审批卡片投影。
    pub pending_approval: Option<AgentApprovalView>,
    /// 是否展开历史会话面板。
    pub history_open: bool,
    /// 历史会话标题过滤词。
    pub history_filter: String,
    /// 历史会话是否处于多选批量删除模式。
    pub history_select_mode: bool,
    /// 多选模式下已勾选的会话 ID 集合。
    pub selected_history_ids: BTreeSet<String>,
    /// 正在行内重命名的历史会话 ID。
    pub renaming_session_id: Option<String>,
    /// 行内重命名输入草稿。
    pub rename_draft: String,
    /// 生成中排队的补充要求队列（当前生成/工具轮结束后按序自动接续发送）。
    pub pending_steering: Vec<String>,
    /// 已展开查看详情的工具调用 ID 集合。
    pub expanded_tool_ids: BTreeSet<String>,
    /// 已展开查看推理过程的消息下标集合。
    pub expanded_reasoning_ids: BTreeSet<usize>,
    /// 当前会话的调研任务计划进度条（由 `update_research_plan` 驱动）。
    pub plan: Option<AgentPlanView>,
    /// 调研计划清单是否展开（默认折叠为单行进度条以减少底部拥挤）。
    pub plan_expanded: bool,
    /// 最近一次构建的引文图摘要（用于顶栏徽标与一键打开三栏引文图视图）。
    pub latest_graph_summary: Option<AgentGraphSummaryView>,
}
