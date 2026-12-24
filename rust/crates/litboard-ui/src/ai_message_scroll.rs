//! 随流式消息跟随底部，保留用户的手动滚动位置。

use super::AgentPanelState;
use cpui::{Response, ScrollMetrics, Ui};

type Content = (Option<String>, usize, bool, usize, usize, usize);

/// 消息区滚动位置与跟随状态。
#[derive(Debug, Clone)]
pub struct AgentMessageScroll {
    /// 是否随内容增加跟随底部。
    pub auto_scroll_bottom: bool,
    content: Option<Content>,
    metrics: ScrollMetrics,
}

impl Default for AgentMessageScroll {
    /// 新会话默认跟随底部。
    fn default() -> Self {
        Self { auto_scroll_bottom: true, content: None, metrics: ScrollMetrics::default() }
    }
}

impl AgentMessageScroll {
    /// 返回最近一帧的滚动数据。
    pub fn metrics(&self) -> ScrollMetrics { self.metrics }
}

/// 按会话、内容变化和滚动位置更新跟随。
pub(crate) fn update(ui: &mut Ui<'_>, area: &Response, panel: &mut AgentPanelState) {
    let scroll = &mut panel.message_scroll;
    let content = (
        panel.active_session_id.clone(), panel.messages.len(), panel.is_streaming,
        panel.streaming_text.len(), panel.streaming_reasoning.len(), panel.streaming_tools.len(),
    );
    let reset = scroll.content.as_ref().is_none_or(|previous| previous.0 != content.0);
    let changed = scroll.content.as_ref() != Some(&content);
    if content.1 == 0 && !content.2 {
        if changed { ui.set_scroll_offset(area, 0); }
        scroll.metrics = ui.scroll_metrics(area).unwrap_or_default();
        scroll.auto_scroll_bottom = true;
    } else {
        follow_messages(ui, area, scroll, reset, changed);
    }
    scroll.content = Some(content);
}

/// 保留真实会话的自动吸底与手动滚动。
fn follow_messages(ui: &mut Ui<'_>, area: &Response, scroll: &mut AgentMessageScroll, reset: bool, changed: bool) {
    let following = scroll.auto_scroll_bottom;
    if let Some(metrics) = ui.scroll_metrics(area) {
        scroll.metrics = metrics;
        let gap = metrics.max_offset() - metrics.offset;
        if !reset && gap > 24.0 { scroll.auto_scroll_bottom = false; }
        if gap <= 16.0 { scroll.auto_scroll_bottom = true; }
    }
    if reset || scroll.auto_scroll_bottom && (changed || !following) {
        scroll.auto_scroll_bottom = true;
        ui.scroll_to_end(area);
    }
}
