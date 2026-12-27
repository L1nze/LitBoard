//! LitBoard 精选现代主题（Linear / Cursor / Everforest / Tokyo Night / Rosé Pine）与兼容主题集。

#[path = "selection_motion.rs"]
mod selection_motion;

pub use crate::palette::{UiPalette, rank_chip_colors, tag_tint};
pub(crate) use selection_motion::{feedback_motion, navigation_mark, rail_button, selection_fill, selection_progress, tab_fill, tab_mark};
use crate::theme_specs::spec_for;
use cpui::i18n::Translations;
use cpui::{Appearance, Color, MotionEffect, Theme};

/// 视觉主题预设（内置 6 套高口碑现代主题作为主推循环，同时完整兼容经典主题）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePreset {
    /// Linear Frost（极简浅白）。
    LinearLight,
    /// Cursor Obsidian（曜石极简暗，默认深色）。
    ObsidianDark,
    /// Everforest Mist（林雾森林，默认浅色）。
    EverforestLight,
    /// Rosé Pine Dawn（晨曦玫瑰浅色）。
    RosePineDawn,
    /// Rosé Pine Moon（月影玫瑰深色）。
    RosePineMoon,
    /// 学术经典（兼容保留 Cobalt Slate）。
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
    /// 暖纸书房（兼容保留 Warm Editorial）。
    WarmEditorial,
    /// Catppuccin Mocha（摩卡深色）。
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

impl Default for ThemePreset {
    /// 默认使用林雾森林。
    fn default() -> Self { Self::DEFAULT_LIGHT }
}

impl ThemePreset {
    /// 新安装与系统浅色共用的默认预设。
    pub const DEFAULT_LIGHT: Self = Self::EverforestLight;

    /// 偏好页中所有可选主题的显示顺序。
    pub(crate) const PREFERENCES: [Self; 17] = [
        Self::LinearLight, Self::ObsidianDark, Self::EverforestLight, Self::TokyoNight,
        Self::RosePineDawn, Self::RosePineMoon, Self::AcademicSlate, Self::WarmEditorial,
        Self::GithubLight, Self::Nord, Self::CatppuccinMocha, Self::Dracula, Self::OneDark,
        Self::CatppuccinLatte, Self::OneLight, Self::SolarizedLight, Self::GruvboxLight,
    ];

    /// 兼容 Electron 发布版的 10 套独立亮/暗主题列表。
    pub const ELECTRON_ALL: [ThemePreset; 10] = [
        Self::GithubLight, Self::CatppuccinLatte, Self::SolarizedLight, Self::OneLight,
        Self::GruvboxLight, Self::CatppuccinMocha, Self::Dracula, Self::TokyoNight,
        Self::Nord, Self::OneDark,
    ];

    /// 主推 6 套高口碑现代主题（右上角主题按钮快捷循环列表）。
    pub const ALL: [ThemePreset; 6] = [
        Self::LinearLight, Self::ObsidianDark, Self::EverforestLight,
        Self::TokyoNight, Self::RosePineDawn, Self::RosePineMoon,
    ];

    /// 返回对应的设置主题 ID。
    pub const fn theme_id(self) -> &'static str {
        match self {
            Self::LinearLight => "light-linear",
            Self::ObsidianDark => "dark-obsidian",
            Self::EverforestLight => "light-everforest",
            Self::RosePineDawn => "light-rosepine",
            Self::RosePineMoon => "dark-rosepine",
            Self::AcademicSlate => "academic-slate",
            Self::GithubLight => "light-github",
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
        self.display_name(UiLanguage::ZhCn)
    }

    /// 返回顶栏和偏好共用的主题名称。
    pub const fn display_name(self, language: UiLanguage) -> &'static str {
        let (zh, en) = match self {
            Self::LinearLight => ("极简浅白", "Linear Frost"),
            Self::ObsidianDark => ("曜石极简暗", "Cursor Obsidian"),
            Self::EverforestLight => ("林雾森林", "Everforest Mist"),
            Self::RosePineDawn => ("晨曦玫瑰", "Rosé Pine Dawn"),
            Self::RosePineMoon => ("月影玫瑰", "Rosé Pine Moon"),
            Self::AcademicSlate => ("学术经典", "Academic Slate"),
            Self::GithubLight => ("GitHub Light", "GitHub Light"),
            Self::CatppuccinLatte => ("Catppuccin Latte", "Catppuccin Latte"),
            Self::SolarizedLight => ("Solarized Light", "Solarized Light"),
            Self::OneLight => ("One Light", "One Light"),
            Self::GruvboxLight => ("Gruvbox Light", "Gruvbox Light"),
            Self::WarmEditorial => ("暖纸书房", "Warm Editorial"),
            Self::CatppuccinMocha => ("Catppuccin Mocha", "Catppuccin Mocha"),
            Self::Dracula => ("Dracula", "Dracula"),
            Self::TokyoNight => ("东京夜色", "Tokyo Night"),
            Self::Nord => ("极光 Nord", "Nord"),
            Self::OneDark => ("One Dark", "One Dark"),
        };
        match language { UiLanguage::ZhCn => zh, UiLanguage::EnUs => en }
    }

    /// 返回预设简短风格副标题。
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::LinearLight => "Linear Frost · 浅色",
            Self::ObsidianDark => "Cursor Obsidian · 深色",
            Self::EverforestLight => "Everforest Mist · 护眼",
            Self::RosePineDawn => "Rosé Pine Dawn · 浅色",
            Self::RosePineMoon => "Rosé Pine Moon · 深色",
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

    /// 在 6 套最受欢迎的现代亮/暗主题间循环切换。
    pub const fn next(self) -> Self {
        match self {
            Self::LinearLight => Self::ObsidianDark,
            Self::ObsidianDark => Self::EverforestLight,
            Self::EverforestLight => Self::TokyoNight,
            Self::TokyoNight => Self::RosePineDawn,
            Self::RosePineDawn => Self::RosePineMoon,
            Self::RosePineMoon => Self::LinearLight,
            other if other.is_dark() => Self::LinearLight,
            _ => Self::ObsidianDark,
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
        match self { Self::System => Appearance::System, Self::Light => Appearance::Light, Self::Dark => Appearance::Dark }
    }
    /// 返回分段控件索引。
    pub fn as_index(self) -> usize {
        match self { Self::System => 0, Self::Light => 1, Self::Dark => 2 }
    }
    /// 从分段控件索引还原外观模式。
    pub fn from_index(index: usize) -> Self {
        match index { 1 => Self::Light, 2 => Self::Dark, _ => Self::System }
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
    pub fn tag(self) -> &'static str { match self { Self::ZhCn => "zh-CN", Self::EnUs => "en-US" } }
    /// 返回分段控件索引。
    pub fn as_index(self) -> usize { match self { Self::ZhCn => 0, Self::EnUs => 1 } }
    /// 从分段控件索引还原语言。
    pub fn from_index(index: usize) -> Self { match index { 1 => Self::EnUs, _ => Self::ZhCn } }
}

/// 安装内嵌的中英文 Fluent 翻译资源。
pub fn install_translations() {
    Translations::new()
        .add("zh-CN", include_str!("../locales/zh-CN/app.ftl"))
        .add("en-US", include_str!("../locales/en-US/app.ftl"))
        .install();
}

/// 构建指定主题预设对应的完整 CPUI `Theme`。
pub fn theme_for_preset(preset: ThemePreset) -> Theme {
    let s = spec_for(preset);
    let base = if s.is_dark { Theme::dark() } else { Theme::light() };
    let border_a = if s.is_dark { 0.045 } else { 0.05 };
    let strong_a = if s.is_dark { 0.10 } else { 0.11 };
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
        selection: Color::hex(s.accent).alpha(if s.is_dark { 0.24 } else { 0.14 }),
        motion: 0.065,
        ..base.with_font_size(13).with_radius(7.0).compact().with_motion_effect(MotionEffect::Scroll, false)
    }
}

/// 构建默认浅色主题（林雾森林）。
pub fn litboard_light_theme() -> Theme {
    theme_for_preset(ThemePreset::DEFAULT_LIGHT)
}

/// 构建默认深色主题（Cursor Obsidian 曜石极简暗）。
pub fn litboard_dark_theme() -> Theme {
    theme_for_preset(ThemePreset::ObsidianDark)
}
