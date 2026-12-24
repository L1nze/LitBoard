//! 状态模型中的待发送和已保存附件。

/// 待随下条消息发送的附件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAttachmentChipView {
    /// 文件名。
    pub name: String,
    /// 类型徽标。
    pub kind: String,
    /// 可读大小。
    pub size_label: String,
}

/// 已保存附件的按钮与提示内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSavedAttachment {
    /// 按钮显示名。
    pub caption: String,
    /// 附件类型和大小。
    pub details: String,
    /// 已登记的附件链接。
    pub link: String,
}
