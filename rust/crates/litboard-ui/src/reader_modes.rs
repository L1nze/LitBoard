//! 阅读器画布工具与纸面底色。

/// 阅读器画布鼠标交互工具模式（划词选字 / 框选识公式与图表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderToolMode {
    /// 在 PDF 渲染画布上拖拽划词，按 PDFium 字符级 Quad 命中精确文本。
    #[default]
    TextSelect,
    /// 在 PDF 页面上框选区域截图，发送至多模态 VLM 识别公式与图表。
    FormulaCrop,
}

/// 阅读器纸面底色主题（保留原色 / 护眼羊皮纸 / 夜间柔和反相）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderPaperTheme {
    /// 保留 PDF 原始纸面与图文色彩。
    #[default]
    Original,
    /// 护眼羊皮纸暖色纸面。
    Sepia,
    /// 夜间柔和反相深色纸面。
    NightInvert,
}

impl ReaderPaperTheme {
    /// 循环切换下一档阅读纸面底色。
    pub const fn next(self) -> Self {
        match self {
            Self::Original => Self::Sepia,
            Self::Sepia => Self::NightInvert,
            Self::NightInvert => Self::Original,
        }
    }

    /// 返回阅读底色按钮展示文案。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "保留原色",
            Self::Sepia => "羊皮纸",
            Self::NightInvert => "夜间",
        }
    }

    /// 返回纸面外框底色十六进制 RGB。
    pub const fn paper_bg_hex(self) -> u32 {
        match self {
            Self::Original => 0xffffff,
            Self::Sepia => 0xf6eedb,
            Self::NightInvert => 0x1e2028,
        }
    }
}
