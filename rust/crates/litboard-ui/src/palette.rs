//! 全 10 套 Electron 亮/暗主题与策展预设的三层表面语义色板与标签色彩派生。

use crate::theme::ThemePreset;
use crate::theme_specs::{ThemeColorSpec, spec_for};
use cpui::Color;

/// 补充 CPUI `Theme` 之外的三层表面与语义微色令牌。
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// 斑马纹奇偶交替行底色（对齐 `css/style.css` `--row-alt`）。
    pub row_alt: Color,
    /// 次级正文颜色。
    pub text_secondary: Color,
}

impl UiPalette {
    /// 根据当前主题预设生成配套三层纵深语义色板。
    pub fn for_preset(preset: ThemePreset) -> Self {
        palette_from_spec(spec_for(preset))
    }
}

/// 由主题十六进制规格统一构建 `UiPalette`。
fn palette_from_spec(s: ThemeColorSpec) -> UiPalette {
    let soft_a = if s.is_dark { 0.15 } else { 0.11 };
    let row_a = if s.is_dark { 0.045 } else { 0.035 };
    UiPalette {
        topbar_bg: Color::hex(s.topbar),
        tabbar_bg: Color::hex(s.tabbar),
        sidebar_bg: Color::hex(s.sidebar),
        rail_bg: Color::hex(s.rail),
        page_bg: Color::hex(s.page),
        card_bg: Color::hex(s.surface),
        surface_2: Color::hex(s.surface_2),
        accent_soft: Color::hex(s.accent).alpha(soft_a),
        accent_text: Color::hex(s.accent_text),
        green_soft: Color::hex(s.success).alpha(0.13),
        green_text: Color::hex(s.success),
        amber_soft: Color::hex(s.warning).alpha(0.14),
        amber_text: Color::hex(s.warning),
        danger_soft: Color::hex(s.danger).alpha(0.13),
        bar_fill: Color::hex(s.accent),
        bar_dim: Color::hex(s.bar_dim),
        gridline: Color::hex(s.gridline),
        row_alt: Color::hex(s.border_rgb).alpha(row_a),
        text_secondary: Color::hex(s.fg_secondary),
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

/// 按期刊分区语义返回 `(底色, 边框色, 文字色)`，严格对齐发布版 `.rank-chip` 分级色彩。
pub fn rank_chip_colors(rank: &str, is_dark: bool) -> (Color, Color, Color) {
    let upper = rank.to_ascii_uppercase();
    let (light, dark) = if upper.contains("TOP") {
        ((0xef4444, 0xb91c1c), (0xf87171, 0xfca5a5))
    } else if upper.contains("Q1") || upper.contains("CCF-A") || upper.contains("T1") || rank.contains("1区") {
        ((0x10b981, 0x047857), (0x34d399, 0x6ee7b7))
    } else if upper.contains("Q2") || upper.contains("CCF-B") || rank.contains("2区") {
        ((0x3b82f6, 0x1d4ed8), (0x60a5fa, 0x93c5fd))
    } else if upper.contains("Q3") || upper.contains("CCF-C") || rank.contains("3区") {
        ((0xf59e0b, 0xb45309), (0xfbbf24, 0xfde68a))
    } else {
        ((0x64748b, 0x475569), (0x94a3b8, 0xcbd5e1))
    };
    let (base_hex, fg_hex) = if is_dark { dark } else { light };
    let base = Color::hex(base_hex);
    let (bg_a, bd_a) = if is_dark { (0.16, 0.32) } else { (0.12, 0.28) };
    (base.alpha(bg_a), base.alpha(bd_a), Color::hex(fg_hex))
}
