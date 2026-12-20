//! LitBoard CPUI 主题与 Fluent 国际化配置。

use cpui::i18n::Translations;
use cpui::{Appearance, Color, Theme};

/// 界面外观模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiAppearance {
    /// 跟随操作系统主题。
    #[default]
    System,
    /// 浅色纸感主题。
    Light,
    /// 深色护眼主题。
    Dark,
}

impl UiAppearance {
    /// 转换为 CPUI 外观枚举。
    pub fn to_cpui(self) -> Appearance {
        match self {
            Self::System => Appearance::System,
            Self::Light => Appearance::Light,
            Self::Dark => Appearance::Dark,
        }
    }

    /// 返回分段控件索引。
    pub fn as_index(self) -> usize {
        match self {
            Self::System => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    /// 从分段控件索引还原外观模式。
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::System,
        }
    }
}

/// 支持的界面语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLanguage {
    /// 简体中文。
    #[default]
    ZhCn,
    /// 英文。
    EnUs,
}

impl UiLanguage {
    /// 返回 BCP-47 语言标签。
    pub fn tag(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    /// 返回分段控件索引。
    pub fn as_index(self) -> usize {
        match self {
            Self::ZhCn => 0,
            Self::EnUs => 1,
        }
    }

    /// 从分段控件索引还原语言。
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::EnUs,
            _ => Self::ZhCn,
        }
    }
}

/// 安装内嵌的中英文 Fluent 翻译资源。
pub fn install_translations() {
    Translations::new()
        .add("zh-CN", include_str!("../locales/zh-CN/app.ftl"))
        .add("en-US", include_str!("../locales/en-US/app.ftl"))
        .install();
}

/// 构建 LitBoard 浅色主题（暖白底色与书页蓝强调色）。
pub fn litboard_light_theme() -> Theme {
    Theme::light().with_accent(Color::hex(0x2563eb)).with_radius(6.0)
}

/// 构建 LitBoard 深色主题。
pub fn litboard_dark_theme() -> Theme {
    Theme::dark().with_accent(Color::hex(0x60a5fa)).with_radius(6.0)
}
