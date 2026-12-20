//! LitBoard 主题预设、CPUI `Theme` 构建器与 Fluent 国际化配置。

pub use crate::palette::{UiPalette, rank_chip_colors, tag_tint};
use cpui::i18n::Translations;
use cpui::{Appearance, Color, Theme};

/// 策展视觉主题预设（对齐发布版现代学术仪表盘并拓展暖纸书房风格）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    /// 学术经典（Academic Slate / Paper + 钴蓝强调）。
    #[default]
    AcademicSlate,
    /// 静谧奶白（Catppuccin Latte）。
    CatppuccinLatte,
    /// 深邃夜读（Catppuccin Mocha）。
    CatppuccinMocha,
    /// 暖纸书房（Warm Editorial 琥珀墨韵）。
    WarmEditorial,
}

impl ThemePreset {
    /// 返回所有可选主题预设顺序。
    pub const ALL: [ThemePreset; 4] = [
        Self::AcademicSlate,
        Self::CatppuccinLatte,
        Self::CatppuccinMocha,
        Self::WarmEditorial,
    ];

    /// 返回预设中文展示名。
    pub const fn label(self) -> &'static str {
        match self {
            Self::AcademicSlate => "学术经典",
            Self::CatppuccinLatte => "静谧奶白",
            Self::CatppuccinMocha => "深邃夜读",
            Self::WarmEditorial => "暖纸书房",
        }
    }

    /// 返回预设简短风格副标题。
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::AcademicSlate => "Cobalt Slate · 亮色",
            Self::CatppuccinLatte => "Catppuccin Latte · 柔白",
            Self::CatppuccinMocha => "Catppuccin Mocha · 暗色",
            Self::WarmEditorial => "Warm Editorial · 暖纸",
        }
    }

    /// 判断当前预设是否属于暗色体系。
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::CatppuccinMocha)
    }

    /// 循环切换到下一个策展预设。
    pub const fn next(self) -> Self {
        match self {
            Self::AcademicSlate => Self::CatppuccinMocha,
            Self::CatppuccinMocha => Self::CatppuccinLatte,
            Self::CatppuccinLatte => Self::WarmEditorial,
            Self::WarmEditorial => Self::AcademicSlate,
        }
    }
}

/// 界面外观模式（兼容系统/浅色/深色快捷切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiAppearance {
    /// 跟随操作系统主题。
    #[default]
    System,
    /// 浅色主题。
    Light,
    /// 深色主题。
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

/// 构建指定策展预设对应的完整 CPUI `Theme`。
pub fn theme_for_preset(preset: ThemePreset) -> Theme {
    match preset {
        ThemePreset::AcademicSlate => litboard_light_theme(),
        ThemePreset::CatppuccinLatte => build_latte_theme(),
        ThemePreset::CatppuccinMocha => litboard_dark_theme(),
        ThemePreset::WarmEditorial => build_editorial_theme(),
    }
}

/// 构建默认浅色主题（学术经典 Cobalt Slate）。
pub fn litboard_light_theme() -> Theme {
    Theme {
        background: Color::hex(0xf8f9fb),
        foreground: Color::hex(0x0f172a),
        surface: Color::hex(0xffffff),
        muted: Color::hex(0xf1f3f7),
        muted_foreground: Color::hex(0x5f7086),
        border: Color::hex(0x0f172a).alpha(0.09),
        border_strong: Color::hex(0x0f172a).alpha(0.18),
        accent: Color::hex(0x3b66f5),
        accent_hover: Color::hex(0x2b54e3),
        accent_active: Color::hex(0x1f45c9),
        accent_foreground: Color::hex(0xffffff),
        secondary: Color::hex(0xe9edf5),
        secondary_foreground: Color::hex(0x0f172a),
        success: Color::hex(0x10b981),
        warning: Color::hex(0xf59e0b),
        danger: Color::hex(0xef4444),
        ring: Color::hex(0x3b66f5).alpha(0.22),
        selection: Color::hex(0x3b66f5).alpha(0.16),
        ..Theme::light().with_font_size(13).with_radius(7.0).compact()
    }
}

/// 构建默认深色主题（Catppuccin Mocha）。
pub fn litboard_dark_theme() -> Theme {
    Theme {
        background: Color::hex(0x181825),
        foreground: Color::hex(0xe2e8f7),
        surface: Color::hex(0x1e1e2e),
        muted: Color::hex(0x27273a),
        muted_foreground: Color::hex(0x7f849c),
        border: Color::hex(0xcdd6f4).alpha(0.10),
        border_strong: Color::hex(0xcdd6f4).alpha(0.20),
        accent: Color::hex(0x89b4fa),
        accent_hover: Color::hex(0x9cc0fc),
        accent_active: Color::hex(0x74c7ec),
        accent_foreground: Color::hex(0x11111b),
        secondary: Color::hex(0x313244),
        secondary_foreground: Color::hex(0xe2e8f7),
        success: Color::hex(0xa6e3a1),
        warning: Color::hex(0xf9e2af),
        danger: Color::hex(0xf38ba8),
        danger_foreground: Color::hex(0x11111b),
        ring: Color::hex(0x89b4fa).alpha(0.28),
        selection: Color::hex(0x89b4fa).alpha(0.24),
        ..Theme::dark().with_font_size(13).with_radius(7.0).compact()
    }
}

/// 构建 Catppuccin Latte 主题。
fn build_latte_theme() -> Theme {
    Theme {
        background: Color::hex(0xe6e9ef),
        foreground: Color::hex(0x4c4f69),
        surface: Color::hex(0xf6f8fb),
        muted: Color::hex(0xdce0e8),
        muted_foreground: Color::hex(0x676a84),
        border: Color::hex(0x4c4f69).alpha(0.14),
        border_strong: Color::hex(0x4c4f69).alpha(0.26),
        accent: Color::hex(0x1a5ad0),
        accent_hover: Color::hex(0x174cb0),
        accent_active: Color::hex(0x133e93),
        accent_foreground: Color::hex(0xffffff),
        secondary: Color::hex(0xccd0da),
        secondary_foreground: Color::hex(0x4c4f69),
        success: Color::hex(0x40a02b),
        warning: Color::hex(0xdf8e1d),
        danger: Color::hex(0xd20f39),
        ..litboard_light_theme()
    }
}

/// 构建暖纸书房 Warm Editorial 主题。
fn build_editorial_theme() -> Theme {
    Theme {
        background: Color::hex(0xf7f3ea),
        foreground: Color::hex(0x241e18),
        surface: Color::hex(0xfffdf8),
        muted: Color::hex(0xede6d8),
        muted_foreground: Color::hex(0x786c5e),
        border: Color::hex(0x3c3228).alpha(0.13),
        border_strong: Color::hex(0x3c3228).alpha(0.25),
        accent: Color::hex(0x9a5b13),
        accent_hover: Color::hex(0x814b0e),
        accent_active: Color::hex(0x6b3d0a),
        accent_foreground: Color::hex(0xffffff),
        secondary: Color::hex(0xe6decd),
        secondary_foreground: Color::hex(0x241e18),
        success: Color::hex(0x3d7a4a),
        warning: Color::hex(0xc47d17),
        danger: Color::hex(0xc43c35),
        ..litboard_light_theme()
    }
}
