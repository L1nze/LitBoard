//! Electron 发布版 10 套亮/暗主题与策展预设的精确色彩规格表（源自 `css/style.css`）。

use crate::theme::ThemePreset;

/// 单套主题的完整十六进制颜色规格（用于统一派生 `cpui::Theme` 与 `UiPalette`）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThemeColorSpec {
    /// 是否暗色体系。
    pub is_dark: bool,
    /// 画布底色（`--page`）。
    pub page: u32,
    /// 卡片/主表面色（`--surface-1`）。
    pub surface: u32,
    /// 次级容器底色（`--surface-2`）。
    pub surface_2: u32,
    /// 三级容器/二级按钮底色（`--surface-3`）。
    pub surface_3: u32,
    /// 侧栏底色（`--sidebar-bg`）。
    pub sidebar: u32,
    /// 顶栏底色。
    pub topbar: u32,
    /// 标签条底色。
    pub tabbar: u32,
    /// 右侧图标轨底色。
    pub rail: u32,
    /// 主文字色（`--text-primary`）。
    pub fg: u32,
    /// 次级文字色（`--text-secondary`）。
    pub fg_secondary: u32,
    /// 弱化文字色（`--text-muted`）。
    pub fg_muted: u32,
    /// 边框基色（叠加透明度）。
    pub border_rgb: u32,
    /// 强调色（`--accent`）。
    pub accent: u32,
    /// 强调悬停色（`--accent-hover`）。
    pub accent_hover: u32,
    /// 强调激活色。
    pub accent_active: u32,
    /// 强调文字色（`--accent-text`）。
    pub accent_text: u32,
    /// 强调色上的前景文字（`--on-accent`）。
    pub on_accent: u32,
    /// 语义成功色。
    pub success: u32,
    /// 语义警告/琥珀色。
    pub warning: u32,
    /// 语义危险色。
    pub danger: u32,
    /// 柱状图弱柱色（`--series-1-dim`）。
    pub bar_dim: u32,
    /// 图表网格线色（`--gridline`）。
    pub gridline: u32,
}

/// 返回指定主题预设对应的完整颜色规格。
pub(crate) const fn spec_for(preset: ThemePreset) -> ThemeColorSpec {
    match preset {
        ThemePreset::AcademicSlate => SPEC_ACADEMIC_SLATE,
        ThemePreset::GithubLight => SPEC_GITHUB_LIGHT,
        ThemePreset::CatppuccinLatte => SPEC_CATPPUCCIN_LATTE,
        ThemePreset::SolarizedLight => SPEC_SOLARIZED_LIGHT,
        ThemePreset::OneLight => SPEC_ONE_LIGHT,
        ThemePreset::GruvboxLight => SPEC_GRUVBOX_LIGHT,
        ThemePreset::WarmEditorial => SPEC_WARM_EDITORIAL,
        ThemePreset::CatppuccinMocha => SPEC_CATPPUCCIN_MOCHA,
        ThemePreset::Dracula => SPEC_DRACULA,
        ThemePreset::TokyoNight => SPEC_TOKYO_NIGHT,
        ThemePreset::Nord => SPEC_NORD,
        ThemePreset::OneDark => SPEC_ONE_DARK,
    }
}

const SPEC_ACADEMIC_SLATE: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xf8f9fb, surface: 0xffffff, surface_2: 0xf1f3f7, surface_3: 0xe9edf5,
    sidebar: 0xeaeef4, topbar: 0xffffff, tabbar: 0xeff2f7, rail: 0xe4e9f1,
    fg: 0x0f172a, fg_secondary: 0x475569, fg_muted: 0x5f7086, border_rgb: 0x0f172a,
    accent: 0x3b66f5, accent_hover: 0x2b54e3, accent_active: 0x1f45c9, accent_text: 0x234bd4,
    on_accent: 0xffffff, success: 0x10b981, warning: 0xf59e0b, danger: 0xef4444,
    bar_dim: 0xbfd1fd, gridline: 0xe5ebf4,
};

const SPEC_GITHUB_LIGHT: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xf6f8fa, surface: 0xffffff, surface_2: 0xf6f8fa, surface_3: 0xeaeef2,
    sidebar: 0xeceff3, topbar: 0xffffff, tabbar: 0xeaeef2, rail: 0xe2e6eb,
    fg: 0x1f2328, fg_secondary: 0x656d76, fg_muted: 0x68727d, border_rgb: 0x1f2328,
    accent: 0x0969da, accent_hover: 0x0860ca, accent_active: 0x0550ae, accent_text: 0x0969da,
    on_accent: 0xffffff, success: 0x1a7f37, warning: 0x9a6700, danger: 0xcf222e,
    bar_dim: 0xb6d7ff, gridline: 0xd8dee4,
};

const SPEC_CATPPUCCIN_LATTE: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xe6e9ef, surface: 0xeff1f5, surface_2: 0xe6e9ef, surface_3: 0xccd0da,
    sidebar: 0xdce0e8, topbar: 0xeff1f5, tabbar: 0xe0e4ec, rail: 0xd4d8e2,
    fg: 0x4c4f69, fg_secondary: 0x6c6f85, fg_muted: 0x676a84, border_rgb: 0x4c4f69,
    accent: 0x1a5ad0, accent_hover: 0x174cb0, accent_active: 0x133e93, accent_text: 0x1e66f5,
    on_accent: 0xffffff, success: 0x40a02b, warning: 0xdf8e1d, danger: 0xd20f39,
    bar_dim: 0xb3c8f9, gridline: 0xdce0e8,
};

const SPEC_SOLARIZED_LIGHT: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xfdf6e3, surface: 0xfcf4dc, surface_2: 0xeee8d5, surface_3: 0xe0d7be,
    sidebar: 0xeee8d5, topbar: 0xfcf4dc, tabbar: 0xeae3ce, rail: 0xe3dbc4,
    fg: 0x073642, fg_secondary: 0x586e75, fg_muted: 0x839496, border_rgb: 0x586e75,
    accent: 0x1a6fb0, accent_hover: 0x155e97, accent_active: 0x114d7c, accent_text: 0x268bd2,
    on_accent: 0xffffff, success: 0x859900, warning: 0xb58900, danger: 0xdc322f,
    bar_dim: 0x9ecbed, gridline: 0xeee8d5,
};

const SPEC_ONE_LIGHT: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xf0f0f1, surface: 0xfafafa, surface_2: 0xeaeaeb, surface_3: 0xdbdbdc,
    sidebar: 0xe2e4e7, topbar: 0xfafafa, tabbar: 0xe6e6e8, rail: 0xdcdcde,
    fg: 0x383a42, fg_secondary: 0x696c77, fg_muted: 0x888a92, border_rgb: 0x383a42,
    accent: 0x4078f2, accent_hover: 0x2f66df, accent_active: 0x2455c4, accent_text: 0x4078f2,
    on_accent: 0xffffff, success: 0x50a14f, warning: 0xc18401, danger: 0xe45649,
    bar_dim: 0xb0c7fa, gridline: 0xeaeaeb,
};

const SPEC_GRUVBOX_LIGHT: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xf2e5bc, surface: 0xfbf1c7, surface_2: 0xebdbb2, surface_3: 0xd5c4a1,
    sidebar: 0xe9dcb4, topbar: 0xfbf1c7, tabbar: 0xebdbb2, rail: 0xe0d1a8,
    fg: 0x282828, fg_secondary: 0x504945, fg_muted: 0x7c6f64, border_rgb: 0x3c3836,
    accent: 0x8f5a0d, accent_hover: 0x7a4c0a, accent_active: 0x663f08, accent_text: 0x945f0d,
    on_accent: 0xffffff, success: 0x79740e, warning: 0xd79921, danger: 0xcc241d,
    bar_dim: 0xe0bc7a, gridline: 0xebdbb2,
};

const SPEC_WARM_EDITORIAL: ThemeColorSpec = ThemeColorSpec {
    is_dark: false, page: 0xf7f3ea, surface: 0xfffdf8, surface_2: 0xf1eadc, surface_3: 0xe6decd,
    sidebar: 0xede6d8, topbar: 0xfffdf8, tabbar: 0xf0eadc, rail: 0xe5dccb,
    fg: 0x241e18, fg_secondary: 0x5a5045, fg_muted: 0x786c5e, border_rgb: 0x3c3228,
    accent: 0x9a5b13, accent_hover: 0x814b0e, accent_active: 0x6b3d0a, accent_text: 0x874d0d,
    on_accent: 0xffffff, success: 0x3d7a4a, warning: 0xc47d17, danger: 0xc43c35,
    bar_dim: 0xdfc39a, gridline: 0xe8dfd0,
};

const SPEC_CATPPUCCIN_MOCHA: ThemeColorSpec = ThemeColorSpec {
    is_dark: true, page: 0x181825, surface: 0x1e1e2e, surface_2: 0x27273a, surface_3: 0x313244,
    sidebar: 0x11111b, topbar: 0x1e1e2e, tabbar: 0x11111b, rail: 0x0e0e17,
    fg: 0xe2e8f7, fg_secondary: 0xb0b9cf, fg_muted: 0x7f849c, border_rgb: 0xcdd6f4,
    accent: 0x89b4fa, accent_hover: 0x9cc0fc, accent_active: 0x74c7ec, accent_text: 0xb4befe,
    on_accent: 0x11111b, success: 0xa6e3a1, warning: 0xf9e2af, danger: 0xf38ba8,
    bar_dim: 0x3e4b6b, gridline: 0x2b2b3d,
};

const SPEC_DRACULA: ThemeColorSpec = ThemeColorSpec {
    is_dark: true, page: 0x21222c, surface: 0x282a36, surface_2: 0x343746, surface_3: 0x44475a,
    sidebar: 0x17181f, topbar: 0x282a36, tabbar: 0x17181f, rail: 0x13141a,
    fg: 0xf8f8f2, fg_secondary: 0xd0d2db, fg_muted: 0x6272a4, border_rgb: 0xf8f8f2,
    accent: 0xbd93f9, accent_hover: 0xcaa7fa, accent_active: 0xff79c6, accent_text: 0xbd93f9,
    on_accent: 0x1e1f29, success: 0x50fa7b, warning: 0xf1fa8c, danger: 0xff5555,
    bar_dim: 0x54486d, gridline: 0x343746,
};

const SPEC_TOKYO_NIGHT: ThemeColorSpec = ThemeColorSpec {
    is_dark: true, page: 0x16161e, surface: 0x1a1b26, surface_2: 0x24283b, surface_3: 0x2f354d,
    sidebar: 0x0f0f15, topbar: 0x1a1b26, tabbar: 0x0f0f15, rail: 0x0b0b10,
    fg: 0xd5dcf8, fg_secondary: 0xb4bbdd, fg_muted: 0x565f89, border_rgb: 0xc0caf5,
    accent: 0x7aa2f7, accent_hover: 0x8eb2fc, accent_active: 0xbb9af7, accent_text: 0x7aa2f7,
    on_accent: 0x15161e, success: 0x9ece6a, warning: 0xe0af68, danger: 0xf7768e,
    bar_dim: 0x364466, gridline: 0x24283b,
};

const SPEC_NORD: ThemeColorSpec = ThemeColorSpec {
    is_dark: true, page: 0x242933, surface: 0x2e3440, surface_2: 0x3b4252, surface_3: 0x434c5e,
    sidebar: 0x1b1f27, topbar: 0x2e3440, tabbar: 0x1b1f27, rail: 0x161920,
    fg: 0xeceff4, fg_secondary: 0xd8dee9, fg_muted: 0x7b88a1, border_rgb: 0xeceff4,
    accent: 0x88c0d0, accent_hover: 0x8fbcbb, accent_active: 0x81a1c1, accent_text: 0x88c0d0,
    on_accent: 0x1d222b, success: 0xa3be8c, warning: 0xebcb8b, danger: 0xbf616a,
    bar_dim: 0x435664, gridline: 0x3b4252,
};

const SPEC_ONE_DARK: ThemeColorSpec = ThemeColorSpec {
    is_dark: true, page: 0x21252b, surface: 0x282c34, surface_2: 0x2c313a, surface_3: 0x3e4451,
    sidebar: 0x181b20, topbar: 0x282c34, tabbar: 0x181b20, rail: 0x14171c,
    fg: 0xd7dae0, fg_secondary: 0x9ba3b1, fg_muted: 0x5c6370, border_rgb: 0xabb2bf,
    accent: 0x61afef, accent_hover: 0x73b9f3, accent_active: 0x56b6c2, accent_text: 0x61afef,
    on_accent: 0x181b20, success: 0x98c379, warning: 0xe5c07b, danger: 0xe06c75,
    bar_dim: 0x354d66, gridline: 0x2c313a,
};
