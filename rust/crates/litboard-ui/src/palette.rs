//! 四套策展视觉主题的补充三层表面语义色板与标签色彩派生。

use crate::theme::ThemePreset;
use cpui::Color;

/// 补充 CPUI `Theme` 之外的三层表面与语义微色令牌。
#[derive(Debug, Clone, Copy)]
pub struct UiPalette {
    /// 顶栏背景色。
    pub topbar_bg: Color,
    /// 顶层标签条背景色。
    pub tabbar_bg: Color,
    /// 左右侧栏纵深底色。
    pub sidebar_bg: Color,
    /// 最右 42px 图标轨底色。
    pub rail_bg: Color,
    /// 中间画布底色。
    pub page_bg: Color,
    /// 统计卡与矩阵卡纯表面色。
    pub card_bg: Color,
    /// 次级芯片或分段容器底色。
    pub surface_2: Color,
    /// 弱强调底色（选中行、选中胶囊）。
    pub accent_soft: Color,
    /// 强强调文字色。
    pub accent_text: Color,
    /// 语义成功弱底色。
    pub green_soft: Color,
    /// 语义成功文字色。
    pub green_text: Color,
    /// 语义琥珀弱底色。
    pub amber_soft: Color,
    /// 语义琥珀文字色。
    pub amber_text: Color,
    /// 语义危险弱底色。
    pub danger_soft: Color,
    /// 柱状图主柱颜色。
    pub bar_fill: Color,
    /// 柱状图弱柱颜色。
    pub bar_dim: Color,
    /// 图表网格与基准线颜色。
    pub gridline: Color,
    /// 次级正文颜色。
    pub text_secondary: Color,
}

impl UiPalette {
    /// 根据当前主题预设生成配套三层纵深语义色板。
    pub fn for_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::AcademicSlate => slate_palette(),
            ThemePreset::CatppuccinLatte => latte_palette(),
            ThemePreset::CatppuccinMocha => mocha_palette(),
            ThemePreset::WarmEditorial => editorial_palette(),
        }
    }
}

/// 学术经典（亮色三层纵深：侧栏 `#eaeef4` / 画布 `#f8f9fb` / 卡片 `#ffffff`）。
fn slate_palette() -> UiPalette {
    UiPalette {
        topbar_bg: Color::hex(0xffffff),
        tabbar_bg: Color::hex(0xeff2f7),
        sidebar_bg: Color::hex(0xeaeef4),
        rail_bg: Color::hex(0xe4e9f1),
        page_bg: Color::hex(0xf8f9fb),
        card_bg: Color::hex(0xffffff),
        surface_2: Color::hex(0xf1f3f7),
        accent_soft: Color::hex(0x3b66f5).alpha(0.11),
        accent_text: Color::hex(0x234bd4),
        green_soft: Color::hex(0x10b981).alpha(0.12),
        green_text: Color::hex(0x059669),
        amber_soft: Color::hex(0xf59e0b).alpha(0.14),
        amber_text: Color::hex(0xb45309),
        danger_soft: Color::hex(0xef4444).alpha(0.12),
        bar_fill: Color::hex(0x3b66f5),
        bar_dim: Color::hex(0xbfd1fd),
        gridline: Color::hex(0xe5ebf4),
        text_secondary: Color::hex(0x475569),
    }
}

/// 静谧奶白（Catppuccin Latte）。
fn latte_palette() -> UiPalette {
    UiPalette {
        topbar_bg: Color::hex(0xeff1f5),
        tabbar_bg: Color::hex(0xe0e4ec),
        sidebar_bg: Color::hex(0xdce0e8),
        rail_bg: Color::hex(0xd4d8e2),
        page_bg: Color::hex(0xe6e9ef),
        card_bg: Color::hex(0xf6f8fb),
        surface_2: Color::hex(0xe2e6ee),
        accent_soft: Color::hex(0x1a5ad0).alpha(0.12),
        accent_text: Color::hex(0x1a5ad0),
        green_soft: Color::hex(0x40a02b).alpha(0.13),
        green_text: Color::hex(0x2f7d1f),
        amber_soft: Color::hex(0xdf8e1d).alpha(0.15),
        amber_text: Color::hex(0xb36d0e),
        danger_soft: Color::hex(0xd20f39).alpha(0.12),
        bar_fill: Color::hex(0x1e66f5),
        bar_dim: Color::hex(0xb3c8f9),
        gridline: Color::hex(0xd8dde8),
        text_secondary: Color::hex(0x5c5f77),
    }
}

/// 深邃夜读（Catppuccin Mocha：侧栏 `#11111b` / 画布 `#181825` / 卡片 `#1e1e2e`）。
fn mocha_palette() -> UiPalette {
    UiPalette {
        topbar_bg: Color::hex(0x141421),
        tabbar_bg: Color::hex(0x11111b),
        sidebar_bg: Color::hex(0x11111b),
        rail_bg: Color::hex(0x0e0e17),
        page_bg: Color::hex(0x181825),
        card_bg: Color::hex(0x1e1e2e),
        surface_2: Color::hex(0x27273a),
        accent_soft: Color::hex(0x89b4fa).alpha(0.16),
        accent_text: Color::hex(0xb4befe),
        green_soft: Color::hex(0xa6e3a1).alpha(0.14),
        green_text: Color::hex(0xa6e3a1),
        amber_soft: Color::hex(0xf9e2af).alpha(0.14),
        amber_text: Color::hex(0xf9e2af),
        danger_soft: Color::hex(0xf38ba8).alpha(0.16),
        bar_fill: Color::hex(0x89b4fa),
        bar_dim: Color::hex(0x3e4b6b),
        gridline: Color::hex(0x2b2b3d),
        text_secondary: Color::hex(0xb0b9cf),
    }
}

/// 暖纸书房（Warm Editorial 羊皮纸感 + 琥珀墨色）。
fn editorial_palette() -> UiPalette {
    UiPalette {
        topbar_bg: Color::hex(0xfffdf8),
        tabbar_bg: Color::hex(0xf0eadc),
        sidebar_bg: Color::hex(0xede6d8),
        rail_bg: Color::hex(0xe5dccb),
        page_bg: Color::hex(0xf7f3ea),
        card_bg: Color::hex(0xfffdf8),
        surface_2: Color::hex(0xf1eadc),
        accent_soft: Color::hex(0x9a5b13).alpha(0.12),
        accent_text: Color::hex(0x874d0d),
        green_soft: Color::hex(0x3d7a4a).alpha(0.13),
        green_text: Color::hex(0x2f643a),
        amber_soft: Color::hex(0xc47d17).alpha(0.15),
        amber_text: Color::hex(0x9a5b13),
        danger_soft: Color::hex(0xc43c35).alpha(0.12),
        bar_fill: Color::hex(0x9a5b13),
        bar_dim: Color::hex(0xdfc39a),
        gridline: Color::hex(0xe8dfd0),
        text_secondary: Color::hex(0x5a5045),
    }
}

/// 按标签名稳定派生柔和的学术分类色彩（支持自定义 hex 覆写）。
pub fn tag_tint(name: &str, custom_hex: Option<u32>, is_dark: bool) -> (Color, Color) {
    const PALETTE: [u32; 6] = [0x3b66f5, 0x0ea5e9, 0x10b981, 0xd97706, 0x8b5cf6, 0xe11d48];
    let hex = custom_hex.unwrap_or_else(|| {
        let sum = name.bytes().fold(0usize, |acc, b| acc.wrapping_add(b as usize));
        PALETTE[sum % PALETTE.len()]
    });
    let base = Color::hex(hex);
    if is_dark {
        (base.alpha(0.20), base.mix(Color::hex(0xffffff), 0.35))
    } else {
        (base.alpha(0.11), base.mix(Color::hex(0x000000), 0.18))
    }
}
