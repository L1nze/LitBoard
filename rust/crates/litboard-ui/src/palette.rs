//! 派生工作区表面、语义强调和分类标记配色。

use crate::theme::ThemePreset;
use crate::theme_specs::{ThemeColorSpec, spec_for};
use cpui::{Color, Gradient};

/// 补充 CPUI 主题的工作区表面与语义色。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiPalette {
    /// 当前帧的标签语种。
    pub language: crate::UiLanguage,
    /// 全窗口底层大气渐变（保留供浮层与大背景引用）。
    pub shell_gradient: Gradient,
    /// 全窗口底层预混合不透明基色（启用 CPUI `plain` 零重绘快路径）。
    pub shell_bg: Color,
    /// 主内容不透明阅读面。
    pub glass_panel: Color,
    /// 不透明导航与次级表面。
    pub glass_sidebar: Color,
    /// 表面之间的低对比分界。
    pub glass_rim: Color,
    /// 悬浮磨砂卡片的柔和环境投影色。
    pub glass_shadow: Color,
    /// 顶栏背景色（保留供子面板兼容引用）。
    pub topbar_bg: Color,
    /// 顶层标签条背景色。
    pub tabbar_bg: Color,
    /// 左右侧栏底色。
    pub sidebar_bg: Color,
    /// 图标轨底色。
    pub rail_bg: Color,
    /// 中间画布基色。
    pub page_bg: Color,
    /// 卡片与不透明弹窗表面色。
    pub card_bg: Color,
    /// 次级芯片或分段容器底色（半透明磨砂微调）。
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
    /// 斑马纹奇偶交替行底色。
    pub row_alt: Color,
    /// 次级正文颜色。
    pub text_secondary: Color,
}

impl UiPalette {
    /// 获取本帧的双语标签。
    pub fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        crate::research_view::t(self.language, zh, en)
    }

    /// 从当前主题预设生成工作区配色。
    pub fn for_preset(preset: ThemePreset) -> Self {
        palette_from_spec(spec_for(preset))
    }
}

/// 根据主题创建界面配色。
fn palette_from_spec(s: ThemeColorSpec) -> UiPalette {
    let (base, accent) = (Color::hex(s.page), Color::hex(s.accent));
    let surface = Color::hex(s.surface);
    let rail = Color::hex(s.rail);
    let sidebar = Color::hex(s.sidebar);
    let shell_bg = rail.mix(base, 0.26);
    let border = Color::hex(s.border_rgb);
    let soft_a = if s.is_dark { 0.16 } else { 0.11 };
    let row_a = if s.is_dark { 0.032 } else { 0.026 };
    UiPalette {
        language: crate::UiLanguage::ZhCn,
        shell_gradient: Gradient::linear(135.0, rail, base).via(sidebar),
        shell_bg, glass_panel: surface,
        glass_sidebar: sidebar, glass_rim: border.alpha(0.17),
        glass_shadow: Color::hex(0x0f172a).alpha(if s.is_dark { 0.24 } else { 0.065 }),
        topbar_bg: Color::hex(s.topbar), tabbar_bg: Color::hex(s.tabbar), sidebar_bg: sidebar,
        rail_bg: rail, page_bg: base,
        card_bg: surface,
        surface_2: Color::hex(s.surface_2),
        accent_soft: accent.alpha(soft_a), accent_text: Color::hex(s.accent_text),
        green_soft: Color::hex(s.success).alpha(0.12), green_text: Color::hex(s.success),
        amber_soft: Color::hex(s.warning).alpha(0.13), amber_text: Color::hex(s.warning),
        danger_soft: Color::hex(s.danger).alpha(0.13),
        bar_fill: accent, bar_dim: Color::hex(s.bar_dim),
        gridline: Color::hex(s.gridline),
        row_alt: border.alpha(row_a),
        text_secondary: Color::hex(s.fg_secondary),
    }
}

/// 按标签名稳定派生克制柔和的磨砂分类色彩（降低饱和度，避免刺眼糖果色）。
pub fn tag_tint(name: &str, custom_hex: Option<u32>, is_dark: bool) -> (Color, Color) {
    const PALETTE: [u32; 6] = [0x5e6ad2, 0x3b82a6, 0x3a8564, 0xb8823c, 0x7c69b8, 0xb45d75];
    let hex = custom_hex.unwrap_or_else(|| {
        let sum = name.bytes().fold(0usize, |acc, b| acc.wrapping_add(b as usize));
        PALETTE[sum % PALETTE.len()]
    });
    let base = Color::hex(hex);
    if is_dark {
        (base.alpha(0.16), base.mix(Color::hex(0xffffff), 0.42))
    } else {
        (base.alpha(0.10), base.mix(Color::hex(0x000000), 0.22))
    }
}

/// 按期刊分区语义返回柔和磨砂 `(底色, 边框色, 文字色)`，区分 Top / 北核 / 中科院 / JCR / IF。
pub fn rank_chip_colors(rank: &str, is_dark: bool) -> (Color, Color, Color) {
    let upper = rank.to_ascii_uppercase();
    let (light, dark) = if upper.contains("TOP") {
        ((0xdc2626, 0xb91c1c), (0xf87171, 0xfca5a5))
    } else if rank.contains("北核") {
        ((0x7c3aed, 0x6d28d9), (0xa78bfa, 0xc4b5fd))
    } else if upper.starts_with("JCR") {
        if upper.contains("Q1") { ((0x0d9488, 0x0f766e), (0x2dd4bf, 0x5eead4)) }
        else if upper.contains("Q2") { ((0x0284c7, 0x0369a1), (0x38bdf8, 0x7dd3fc)) }
        else if upper.contains("Q3") { ((0xc48a2c, 0x996818), (0xe0ac55, 0xf0cc8b)) }
        else { ((0x64748b, 0x475569), (0x94a3b8, 0xcbd5e1)) }
    } else if rank.contains("1区") || upper.contains("CCF-A") || upper.contains("T1") || upper.contains("Q1") {
        ((0x2d8a65, 0x1e6b4c), (0x4cb88c, 0x8ad9b7))
    } else if rank.contains("2区") || upper.contains("CCF-B") || upper.contains("Q2") {
        ((0x4a72c4, 0x31549e), (0x6d93e3, 0xa3bdf0))
    } else if rank.contains("3区") || upper.contains("CCF-C") || upper.contains("Q3") {
        ((0xc48a2c, 0x996818), (0xe0ac55, 0xf0cc8b))
    } else {
        ((0x64748b, 0x475569), (0x94a3b8, 0xcbd5e1))
    };
    let (base_hex, fg_hex) = if is_dark { dark } else { light };
    let base = Color::hex(base_hex);
    let (bg_a, bd_a) = if is_dark { (0.12, 0.17) } else { (0.08, 0.14) };
    (base.alpha(bg_a), base.alpha(bd_a), Color::hex(fg_hex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::theme_for_preset;

    /// 核对六套主题及选中加勾选态的文字对比。
    #[test]
    fn featured_theme_text_reaches_aa_contrast() {
        for preset in ThemePreset::ALL {
            let palette = UiPalette::for_preset(preset);
            let theme = theme_for_preset(preset);
            let selected = palette.card_bg.mix(theme.accent, 0.14);
            let checked = selected.mix(theme.accent, palette.accent_soft.a);
            for surface in [palette.shell_bg, palette.card_bg, palette.sidebar_bg, palette.surface_2, selected, checked] {
                for text in [theme.foreground, palette.text_secondary, theme.muted_foreground, palette.accent_text] {
                    let ratio = contrast_ratio(text, surface);
                    assert!(ratio >= 4.5, "{preset:?}: {text:?} on {surface:?} = {ratio:.2}:1");
                }
            }
            for fill in [theme.accent, theme.accent_hover, theme.accent_active] {
                assert!(contrast_ratio(theme.accent_foreground, fill) >= 4.5, "{preset:?} primary button");
            }
        }
    }

    /// 计算不透明 sRGB 颜色的文字对比度。
    fn contrast_ratio(first: Color, second: Color) -> f32 {
        let a = luminance(first);
        let b = luminance(second);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// 将 sRGB 颜色转换成相对亮度。
    fn luminance(color: Color) -> f32 {
        let [r, g, b] = [color.r, color.g, color.b].map(|c| {
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
}
