//! 窗口配置与生命周期状态机（对齐 `electron/main.js` 默认尺寸与退出保护）。

use crate::deep_link::DeepLinkTarget;

/// 桌面主窗口默认配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowConfig {
    /// 窗口标题。
    pub title: String,
    /// 桌面应用唯一标识。
    pub app_id: String,
    /// 默认宽度（逻辑像素）。
    pub width: u32,
    /// 默认高度（逻辑像素）。
    pub height: u32,
    /// 最小宽度（逻辑像素）。
    pub min_width: u32,
    /// 最小高度（逻辑像素）。
    pub min_height: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "LitBoard".to_owned(),
            app_id: "com.litboard.desktop".to_owned(),
            width: 1280,
            height: 820,
            min_width: 1080,
            min_height: 600,
        }
    }
}

/// 关闭请求裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    /// 可立即关闭窗口。
    AllowClose,
    /// 存在未保存修改，应弹出确认对话框。
    ConfirmDiscard,
}

/// 窗口生命周期状态。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WindowLifecycleState {
    /// 是否存在未保存变更。
    pub dirty: bool,
    /// 是否正在等待用户确认关闭。
    pub confirming_close: bool,
    /// 窗口就绪前暂存的深链目标。
    pub pending_deep_link: Option<DeepLinkTarget>,
}

impl WindowLifecycleState {
    /// 处理系统关闭请求：有未保存改动时拦截并置位确认态。
    pub fn on_close_requested(&mut self) -> CloseDecision {
        if self.dirty {
            self.confirming_close = true;
            CloseDecision::ConfirmDiscard
        } else {
            CloseDecision::AllowClose
        }
    }

    /// 确认放弃未保存修改后放行退出。
    pub fn confirm_discard(&mut self) {
        self.dirty = false;
        self.confirming_close = false;
    }

    /// 取消关闭确认。
    pub fn cancel_close(&mut self) {
        self.confirming_close = false;
    }
}
