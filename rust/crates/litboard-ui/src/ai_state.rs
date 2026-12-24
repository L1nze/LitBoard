//! AI 助手面板纯视图状态、上下文胶囊开关、跨文献笔记子状态与扩展意图动作定义。

use std::collections::BTreeSet;

#[path = "ai_message_scroll.rs"]
pub(crate) mod ai_message_scroll;
pub use ai_message_scroll::AgentMessageScroll;
#[path = "ai_message_actions.rs"]
pub(crate) mod message_actions;
pub use message_actions::{AgentMessageAction, AgentMessageActions, AgentMessageEdit, AgentMessageKey};
/// AI 助手与高级笔记扩展交互动作（挂载于 `UiAction::Agent`）。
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
    /// 选择待保存总结的实际目录。
    SaveDestination(String, AgentSaveDestination),
    /// 继续当前会话中已就绪的计划步骤。
    ResumeResearchPlan,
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
    /// 处理历史消息气泡操作。
    Message(AgentMessageAction),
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
    /// 切换指定上下文胶囊（`paper` / `page` / `selection`）是否随消息发送给 AI。
    ToggleContextChip(String),
    /// 点击 Markdown 中 `litboard://` 深链跳转至目标文献阅读页。
    JumpToLitboardLink(String),
    /// 跳转至旧摘录元数据指向的原文。
    JumpToExcerpt(String),
    /// 同步跨文献主题笔记列表与过期摘录检测结果。
    SyncAdvancedNotes,
    #[doc = "按笔记归属打开侧栏行内编辑。"] BeginInlineNoteEdit { #[doc = "所属文献。"] paper_id: Option<litboard_types::PaperId>, #[doc = "笔记 ID。"] note_id: String },
    #[doc = "保存侧栏编辑后切换到预览。"] FinishInlineNoteEdit,
    #[doc = "保存侧栏新增关联笔记。"] SaveNewPaperNote,
    /// 新建跨文献主题笔记（`paper_id = ""`）并持久化到 SQLite。
    CreateTopicNote {
        /// 主题笔记标题。
        title: String,
        /// Markdown 正文。
        content: String,
    },
    /// 更新指定笔记（本篇笔记或主题笔记）的标题与 Markdown 正文。
    UpdateNote {
        /// 笔记 ID。
        note_id: String,
        /// 新标题。
        title: String,
        /// 新正文。
        content: String,
    },
    /// 软删除指定笔记。
    DeleteNote(String),
    /// 过期摘录：采用来源批注的最新文本与评论并落盘。
    AdoptStaleExcerpt {
        /// 目标笔记 ID。
        note_id: String,
        /// 来源批注 ID。
        annotation_id: String,
    },
    /// 过期摘录：保留当前摘录内容并更新同步基准时间戳。
    KeepStaleExcerpt {
        /// 目标笔记 ID。
        note_id: String,
        /// 来源批注 ID。
        annotation_id: String,
    },
    /// 过期摘录：从笔记中移除来源已删除的摘录块并落盘。
    RemoveStaleExcerpt {
        /// 目标笔记 ID。
        note_id: String,
        /// 来源批注 ID。
        annotation_id: String,
    },
}

/// 模型推理强度选项（对齐 Electron 发布版 `默认 / 低 / 中 / 高`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AgentReasoningEffort {
    #[doc = "沿用模型默认。"] #[default] Default,
    #[doc = "低推理强度。"] Low,
    #[doc = "中等推理强度。"] Medium,
    #[doc = "高推理强度。"] High,
}

impl AgentReasoningEffort {
    /// 返回界面展示中文标签。
    pub const fn label(self) -> &'static str {
        match self { Self::Default => "默认", Self::Low => "低", Self::Medium => "中", Self::High => "高" }
    }

    /// 转换为协议请求体 `reasoning_effort` 字段值。
    pub fn api_value(self) -> Option<String> {
        match self { Self::Default => None, Self::Low => Some("low".into()), Self::Medium => Some("medium".into()), Self::High => Some("high".into()) }
    }

    /// 循环切换到下一档推理强度。
    pub const fn next(self) -> Self {
        match self { Self::Default => Self::Low, Self::Low => Self::Medium, Self::Medium => Self::High, Self::High => Self::Default }
    }
}

/// 可选的服务商与模型预设展示项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProviderPresetView {
    #[doc = "服务商与模型展示名。"] pub label: String,
    #[doc = "服务商展示短名。"] pub provider_name: String,
    #[doc = "端点基础 URL。"] pub base_url: String,
    #[doc = "模型标识。"] pub model: String,
    #[doc = "是否需要配置 API Key。"] pub requires_key: bool,
}

/// AI 助手历史会话索引项投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSessionSummaryView {
    #[doc = "会话 ID。"] pub id: String,
    #[doc = "会话标题。"] pub title: String,
    #[doc = "消息条数。"] pub msg_count: usize,
    #[doc = "最近更新时间展示。"] pub updated_at: String,
}

/// 单条工具调用折叠卡片投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentToolCallView {
    #[doc = "工具调用唯一 ID。"] pub id: String,
    #[doc = "工具名称。"] pub name: String,
    #[doc = "原始调用参数摘要。"] pub args: String,
    #[doc = "执行完成后的结果摘要。"] pub summary: String,
    #[doc = "工具因中断而缺少确认回执。"] pub interrupted: bool,
    #[doc = "是否已完成执行。"] pub finished: bool,
    /// 已登记的工具结果文件。
    pub saved_files: Vec<AgentSavedAttachment>,
}

/// 待用户审批的敏感/写入工具调用卡片投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentApprovalView {
    /// 文件修改预览。
    pub diff: Vec<String>,
    #[doc = "工具调用 ID。"] pub id: String,
    #[doc = "待审批工具名。"] pub tool: String,
    #[doc = "操作摘要与安全说明。"] pub summary: String,
}

/// AI 助手单条消息投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMessageView {
    #[doc = "角色（user / assistant / system / error）。"] pub role: String,
    #[doc = "正文内容。"] pub content: String,
    #[doc = "可选思考推理内容。"] pub reasoning: Option<String>,
    #[doc = "本条消息附带的工具调用卡片列表。"] pub tool_calls: Vec<AgentToolCallView>,
}

#[path = "ai_attachment_state.rs"]
mod attachment_state;
pub use attachment_state::{AgentAttachmentChipView, AgentSavedAttachment};
#[path = "ai_plan_view.rs"]
mod plan_view;
pub use plan_view::{AgentPlanStepView, AgentPlanView, AgentSaveDestination};

/// AI 面板内嵌的最新引文图摘要卡。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentGraphSummaryView {
    #[doc = "节点总数。"] pub node_count: usize,
    #[doc = "引用边数。"] pub edge_count: usize,
    #[doc = "引文社区数。"] pub community_count: usize,
    #[doc = "关键桥文献标题摘要。"] pub key_bridges: Vec<String>,
}

/// 跨文献主题笔记列表项投影（`paper_id == ""`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicNoteItemView {
    #[doc = "笔记 ID。"] pub id: String,
    #[doc = "笔记标题。"] pub title: String,
    #[doc = "Markdown 正文。"] pub content: String,
    #[doc = "正文编辑后需保存原始 HTML。"] pub legacy_html: bool,
}

/// 单条过期摘录提示条投影（来源于 `excerpt_sync`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleExcerptItemView {
    #[doc = "所属笔记 ID。"] pub note_id: String,
    #[doc = "来源批注 ID。"] pub annotation_id: String,
    #[doc = "状态（changed / deleted）。"] pub status: String,
    #[doc = "摘录首行预览。"] pub preview: String,
    #[doc = "回跳原文 `litboard://` 深链。"] pub locate_url: String,
}

/// 右侧批注与笔记面板的高级状态（主题笔记、编辑/预览态与过期摘录同步）。
#[derive(Debug, Clone, Default)]
pub struct AdvancedNotesPanelState {
    #[doc = "当前子页签（0 = 本篇笔记，1 = 主题笔记）。"] pub active_tab: u8,
    #[doc = "跨文献主题笔记列表。"] pub topic_notes: Vec<TopicNoteItemView>,
    #[doc = "当前选中的主题笔记 ID。"] pub selected_topic_id: Option<String>,
    #[doc = "新建主题笔记标题草稿。"] pub new_topic_title: String,
    #[doc = "新建主题笔记内容草稿。"] pub new_topic_content: String,
    #[doc = "正在编辑的笔记 ID。"] pub editing_note_id: Option<String>,
    #[doc = "行内编辑标题草稿。"] pub editing_title: String,
    #[doc = "行内编辑正文草稿。"] pub editing_content: String,
    #[doc = "行内笔记的归属与原始版本。"] pub editing_base: Option<(Option<litboard_types::PaperId>, crate::WorkspaceNoteVersion)>,
    #[doc = "上次提交失败后仍在库缓存中的版本。"] pub editing_attempted: Option<crate::WorkspaceNoteVersion>,
    #[doc = "行内笔记保存错误。"] pub editing_problem: Option<String>,
    #[doc = "检测到的过期/已删除摘录提示列表。"] pub stale_items: Vec<StaleExcerptItemView>,
    #[doc = "是否已完成一次高级笔记状态同步。"] pub synced: bool,
    #[doc = "上次同步时选中的文献 ID。"] pub synced_paper_id: Option<String>,
    #[doc = "上次同步时活动阅读标签的文献 ID。"] pub synced_reader_paper_id: Option<String>,
}

/// AI 助手右侧面板完整视图状态。
#[derive(Debug, Clone, Default)]
pub struct AgentPanelState {
    /// 仅供当前会话下一轮显式开放 OpenAlex 语义查询。
    pub semantic_next: bool,
    #[doc = "磁盘会话索引列表。"] pub sessions: Vec<AgentSessionSummaryView>,
    #[doc = "当前激活会话 ID。"] pub active_session_id: Option<String>,
    #[doc = "当前会话历史消息流。"] pub messages: Vec<AgentMessageView>,
    #[doc = "当前气泡动作与编辑草稿。"] pub message_actions: AgentMessageActions,
    #[doc = "是否显示空会话建议。"] pub show_suggestions: bool,
    #[doc = "待随下一条消息发送的多模态附件。"] pub pending_attachments: Vec<AgentAttachmentChipView>,
    #[doc = "当前会话已落盘附件数。"] pub saved_attachment_count: usize,
    /// 当前会话可点击的已保存附件。
    pub saved_attachments: Vec<AgentSavedAttachment>,
    #[doc = "输入框草稿。"] pub draft_input: String,
    #[doc = "本帧助手正文编辑框是否聚焦。"] pub editor_focused: bool,
    #[doc = "权限模式显示标签。"] pub permission_mode: String,
    #[doc = "当前服务商标签。"] pub provider_label: String,
    #[doc = "当前模型标签。"] pub model_name: String,
    #[doc = "内置可选服务商与模型预设列表。"] pub provider_presets: Vec<AgentProviderPresetView>,
    #[doc = "当前选中的预设下标。"] pub active_preset_index: usize,
    #[doc = "是否展开服务商/模型快捷切换面板。"] pub provider_picker_open: bool,
    #[doc = "快捷配置面板 Base URL 草稿。"] pub quick_base_url: String,
    #[doc = "快捷配置面板模型名草稿。"] pub quick_model: String,
    #[doc = "快捷配置面板 API Key 草稿。"] pub quick_api_key: String,
    #[doc = "当前服务商是否已完成密钥配置。"] pub api_key_configured: bool,
    #[doc = "当前推理强度档位。"] pub reasoning_effort: AgentReasoningEffort,
    #[doc = "是否正处于后台流式生成中。"] pub is_streaming: bool,
    #[doc = "流式生成中的实时正文缓冲。"] pub streaming_text: String,
    #[doc = "流式生成中的实时推理缓冲。"] pub streaming_reasoning: String,
    #[doc = "流式生成中的工具调用卡片列表。"] pub streaming_tools: Vec<AgentToolCallView>,
    #[doc = "消息区跟随底部的状态。"] pub message_scroll: AgentMessageScroll,
    #[doc = "当前运行状态简短文案。"] pub status_text: String,
    #[doc = "当前会话累计输入 Token。"] pub prompt_tokens: u64,
    #[doc = "当前会话累计输出 Token。"] pub completion_tokens: u64,
    #[doc = "当前会话累计总 Token。"] pub total_tokens: u64,
    #[doc = "待审批的写入类工具卡片投影。"] pub pending_approval: Option<AgentApprovalView>,
    #[doc = "是否展开历史会话面板。"] pub history_open: bool,
    #[doc = "历史会话标题过滤词。"] pub history_filter: String,
    #[doc = "历史会话是否处于多选模式。"] pub history_select_mode: bool,
    #[doc = "行内等待确认删除的会话。"] pub pending_history_delete: Vec<String>,
    #[doc = "多选模式下已勾选的会话 ID。"] pub selected_history_ids: BTreeSet<String>,
    #[doc = "正在行内重命名的历史会话 ID。"] pub renaming_session_id: Option<String>,
    #[doc = "行内重命名输入草稿。"] pub rename_draft: String,
    #[doc = "生成中排队的补充要求队列。"] pub pending_steering: Vec<String>,
    #[doc = "已展开查看详情的工具调用 ID。"] pub expanded_tool_ids: BTreeSet<String>,
    #[doc = "已展开查看推理过程的消息下标。"] pub expanded_reasoning_ids: BTreeSet<usize>,
    #[doc = "当前会话的调研任务计划进度条。"] pub plan: Option<AgentPlanView>,
    #[doc = "调研计划清单是否展开。"] pub plan_expanded: bool,
    #[doc = "最近一次构建的引文图摘要。"] pub latest_graph_summary: Option<AgentGraphSummaryView>,
    #[doc = "用户主动关闭/静音的上下文胶囊键集合（paper / page / selection）。"] pub muted_context_chips: BTreeSet<String>,
    #[doc = "右侧批注与笔记面板的高级主题笔记与过期摘录状态。"] pub notes_extra: AdvancedNotesPanelState,
}
