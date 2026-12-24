//! 阅读器翻译来源与请求身份。

use super::ReaderTabView;

/// 译文对应的界面文本来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderTranslationSource {
    /// 划词悬浮栏。
    Popover,
    /// 右侧摘录编辑框。
    Excerpt,
    /// 多模态识别结果。
    Formula,
}

impl ReaderTranslationSource {
    /// 返回当前来源正文；关闭悬浮栏后来源失效。
    pub fn text(self, tab: &ReaderTabView) -> Option<&str> {
        match self {
            Self::Popover if !tab.popover.open => None,
            Self::Popover | Self::Excerpt => Some(&tab.excerpt_text),
            Self::Formula => Some(&tab.vlm_result),
        }
    }
}

/// 冻结启动时的选择与有效设置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderTranslationRequest {
    /// 应用会话内唯一请求序号。
    pub id: u64,
    /// 正文来源。
    pub source: ReaderTranslationSource,
    /// 原始正文。
    pub text: String,
    /// 本次目标语言。
    pub language: String,
    /// 生效的翻译服务商。
    pub provider: String,
    /// 启动时的全局目标语言设置。
    pub configured_target: String,
}

impl ReaderTranslationRequest {
    /// 检查当前正文、弹层和局部语种。
    pub fn matches(&self, tab: &ReaderTabView) -> bool {
        self.source.text(tab) == Some(self.text.as_str()) && self.language == tab.translate_target_lang
    }
}

impl ReaderTabView {
    /// 切换来源或取消时同时清除请求身份和已有译文。
    pub fn invalidate_translation(&mut self) {
        self.translation_request = None;
        self.translation_pending = false;
        self.translate_result.clear();
        self.translate_status.clear();
    }

    /// 文本框、语种或识别内容由 UI 直接修改时使旧请求失效。
    pub fn invalidate_stale_translation(&mut self) {
        if self.translation_request.as_ref().is_some_and(|r| !r.matches(self)) {
            self.invalidate_translation();
        }
    }

    /// 摘录译文时使用产生译文的实际原文。
    pub fn translation_text(&self) -> &str {
        self.translation_request.as_ref().map_or(&self.excerpt_text, |r| &r.text)
    }
}
