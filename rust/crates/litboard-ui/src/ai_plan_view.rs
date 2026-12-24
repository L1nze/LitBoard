//! 调研计划步骤、证据与继续入口的界面数据。

/// 可展示的调研步骤。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPlanStepView {
    #[doc = "步骤短标识。"] pub id: String,
    #[doc = "步骤描述。"] pub content: String,
    #[doc = "状态标签。"] pub status: String,
    #[doc = "证据短编号。"] pub evidence_ids: Vec<String>,
    #[doc = "已核验的前置步骤。"] pub depends_on: Vec<String>,
    #[doc = "已登记的附件名称。"] pub artifacts: Vec<String>,
    #[doc = "状态备注。"] pub note: String,
}

/// 会话计划及其可继续步骤。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentPlanView {
    #[doc = "调研总目标。"] pub goal: String,
    #[doc = "有序步骤。"] pub steps: Vec<AgentPlanStepView>,
}

impl AgentPlanView {
    /// 取依赖已完成的进行中或待办步骤。
    pub fn next_step(&self) -> Option<&AgentPlanStepView> {
        ["in_progress", "pending"].into_iter().find_map(|status| {
            self.steps.iter().find(|s| s.status == status && s.depends_on.iter().all(|id| {
                self.steps.iter().any(|dep| &dep.id == id && dep.status == "completed")
            }))
        })
    }
}

/// 原生保存位置选择的用户动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSaveDestination {
    /// 保存到当前会话目录。
    Session,
    /// 请求原生目录选择器。
    Browse,
    /// 目录选择结果。
    Selected(std::path::PathBuf),
    /// 取消保存。
    Cancel,
}
