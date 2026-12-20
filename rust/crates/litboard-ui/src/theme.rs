//! LitBoard 全 10 套 Electron 亮/暗主题与策展预设、CPUI `Theme` 构建器及 Fluent 国际化。

pub use crate::palette::{UiPalette, rank_chip_colors, tag_tint};
use crate::theme_specs::spec_for;
use cpui::i18n::Translations;
use cpui::{Appearance, Color, Theme};

/// 策展视觉主题预设（完整覆盖 Electron 发布版 10 套亮/暗主题及默认学术预设）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    /// 学术经典（默认亮色 Cobalt Slate）。
    #[default]
    AcademicSlate,
    /// GitHub Light（经典白）。
    GithubLight,
    /// Catppuccin Latte（柔和浅色）。
    CatppuccinLatte,
    /// Solarized Light（日耀米黄）。
    SolarizedLight,
    /// One Light（原子浅灰）。
    OneLight,
    /// Gruvbox Light（复古羊皮）。
    GruvboxLight,
    /// 暖纸书房（Warm Editorial 琥珀墨韵）。
    WarmEditorial,
    /// Catppuccin Mocha（经典摩卡深色）。
    CatppuccinMocha,
    /// Dracula（德古拉紫）。
    Dracula,
    /// Tokyo Night（东京夜色）。
    TokyoNight,
    /// Nord（极光冷灰）。
    Nord,
    /// One Dark（原子深灰）。
    OneDark,
}

impl ThemePreset {
    /// Electron 发布版 10 套独立亮/暗主题列表。
    pub const ELECTRON_ALL: [ThemePreset; 10] = [
        Self::GithubLight,
        Self::CatppuccinLatte,
        Self::SolarizedLight,
        Self::OneLight,
        Self::GruvboxLight,
        Self::CatppuccinMocha,
        Self::Dracula,
        Self::TokyoNight,
        Self::Nord,
        Self::OneDark,
    ];

    /// 返回顶栏快捷循环使用的 4 套策展主题预设。
    pub const ALL: [ThemePreset; 4] = [
        Self::AcademicSlate,
        Self::CatppuccinLatte,
        Self::CatppuccinMocha,
        Self::WarmEditorial,
    ];

    /// 返回对应的 Electron 设置主题 ID。
    pub const fn theme_id(self) -> &'static str {
        match self {
            Self::AcademicSlate | Self::GithubLight => "light-github",
            Self::CatppuccinLatte => "light-catppuccin",
            Self::SolarizedLight => "light-solarized",
            Self::OneLight => "light-onelight",
            Self::GruvboxLight => "light-gruvbox",
            Self::WarmEditorial => "warm-editorial",
            Self::CatppuccinMocha => "dark-catppuccin",
            Self::Dracula => "dark-dracula",
            Self::TokyoNight => "dark-tokyonight",
            Self::Nord => "dark-nord",
            Self::OneDark => "dark-onedark",
        }
    }

    /// 返回预设中文展示名。
    pub const fn label(self) -> &'static str {
        match self {
            Self::AcademicSlate => "学术经典",
            Self::GithubLight => "GitHub Light",
            Self::CatppuccinLatte => "静谧奶白",
            Self::SolarizedLight => "日耀米黄",
            Self::OneLight => "原子浅灰",
            Self::GruvboxLight => "复古羊皮",
            Self::WarmEditorial => "暖纸书房",
            Self::CatppuccinMocha => "深邃夜读",
            Self::Dracula => "德古拉紫",
            Self::TokyoNight => "东京夜色",
            Self::Nord => "极光冷灰",
            Self::OneDark => "原子深灰",
        }
    }

    /// 返回预设简短风格副标题。
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::AcademicSlate => "Cobalt Slate · 亮色",
            Self::GithubLight => "Primer · 亮色",
            Self::CatppuccinLatte => "Catppuccin Latte · 柔白",
            Self::SolarizedLight => "Solarized Light · 米黄",
            Self::OneLight => "One Light · 浅灰",
            Self::GruvboxLight => "Gruvbox Light · 羊皮",
            Self::WarmEditorial => "Warm Editorial · 暖纸",
            Self::CatppuccinMocha => "Catppuccin Mocha · 暗色",
            Self::Dracula => "Dracula · 暗紫",
            Self::TokyoNight => "Tokyo Night · 夜蓝",
            Self::Nord => "Nord · 极光",
            Self::OneDark => "One Dark · 深灰",
        }
    }

    /// 判断当前预设是否属于暗色体系。
    pub const fn is_dark(self) -> bool {
        spec_for(self).is_dark
    }

    /// 循环切换到下一个策展预设。
    pub const fn next(self) -> Self {
        match self {
            Self::AcademicSlate | Self::GithubLight => Self::CatppuccinMocha,
            Self::CatppuccinMocha | Self::Dracula | Self::TokyoNight | Self::Nord | Self::OneDark => Self::CatppuccinLatte,
            Self::CatppuccinLatte | Self::SolarizedLight | Self::OneLight => Self::WarmEditorial,
            Self::WarmEditorial | Self::GruvboxLight => Self::AcademicSlate,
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

/// 构建指定主题预设对应的完整 CPUI `Theme`（全 10 套 Electron 主题独立色值）。
pub fn theme_for_preset(preset: ThemePreset) -> Theme {
    let s = spec_for(preset);
    let base = if s.is_dark { Theme::dark() } else { Theme::light() };
    let border_a = if s.is_dark { 0.10 } else { 0.12 };
    let strong_a = if s.is_dark { 0.20 } else { 0.24 };
    Theme {
        background: Color::hex(s.page),
        foreground: Color::hex(s.fg),
        surface: Color::hex(s.surface),
        muted: Color::hex(s.surface_2),
        muted_foreground: Color::hex(s.fg_muted),
        border: Color::hex(s.border_rgb).alpha(border_a),
        border_strong: Color::hex(s.border_rgb).alpha(strong_a),
        accent: Color::hex(s.accent),
        accent_hover: Color::hex(s.accent_hover),
        accent_active: Color::hex(s.accent_active),
        accent_foreground: Color::hex(s.on_accent),
        secondary: Color::hex(s.surface_3),
        secondary_foreground: Color::hex(s.fg),
        success: Color::hex(s.success),
        warning: Color::hex(s.warning),
        danger: Color::hex(s.danger),
        danger_foreground: Color::hex(s.on_accent),
        ring: Color::hex(s.accent).alpha(0.25),
        selection: Color::hex(s.accent).alpha(if s.is_dark { 0.24 } else { 0.16 }),
        ..base.with_font_size(13).with_radius(7.0).compact()
    }
}

/// 构建默认浅色主题（学术经典 Cobalt Slate）。
pub fn litboard_light_theme() -> Theme {
    theme_for_preset(ThemePreset::AcademicSlate)
}

/// 构建默认深色主题（Catppuccin Mocha）。
pub fn litboard_dark_theme() -> Theme {
    theme_for_preset(ThemePreset::CatppuccinMocha)
}
