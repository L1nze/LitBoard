//! 将持久化的外观和预设应用到窗口。

use super::{LitBoardApp, WindowConfig};
use crate::app_settings::{appearance_for_preset, appearance_for_theme_id, preset_from_theme_id};
use crate::state::DispatchEffects;
use cpui::{Options, Theme, Ui};
use litboard_ui::{ThemePreset, UiAppearance, litboard_dark_theme, litboard_light_theme, theme_for_preset};

impl LitBoardApp {
    /// 构建使用默认主题的原生窗口选项。
    pub fn window_options(config: &WindowConfig) -> Options {
        Self::window_options_for_theme(config, ThemePreset::DEFAULT_LIGHT.theme_id())
    }

    /// 按保存主题构建原生窗口和加载页选项。
    pub fn window_options_for_theme(config: &WindowConfig, theme_id: &str) -> Options {
        Self::window_options_for_preferences(config, theme_id, false)
    }

    /// 为加载页和工作区窗口应用外观偏好。
    pub fn window_options_for_preferences(config: &WindowConfig, theme_id: &str, reduce_motion: bool) -> Options {
        let appearance = appearance_for_theme_id(theme_id);
        let preset = (appearance != UiAppearance::System).then(|| preset_from_theme_id(theme_id));
        let (light, dark) = theme_pair(preset, reduce_motion);
        Options::new(config.title.clone())
            .app_id(config.app_id.clone())
            .size(config.width, config.height)
            .min_size(config.min_width, config.min_height)
            .centered()
            .decorations(false)
            .themes(light, dark)
            .appearance(appearance.to_cpui())
    }
}

/// 根据外观或主题预设更新窗口主题。
pub(super) fn apply_appearance(ui: &mut Ui<'_>, fx: &DispatchEffects, reduce_motion: bool) {
    let preset = fx.theme_preset.filter(|_| fx.appearance != Some(UiAppearance::System));
    let Some(appearance) = preset.map(appearance_for_preset).or(fx.appearance) else { return };
    let (light, dark) = theme_pair(preset, reduce_motion);
    ui.set_themes(light, dark);
    ui.set_appearance(appearance.to_cpui());
}

/// 构建 CPUI 可广播的浅色和深色主题对。
fn theme_pair(preset: Option<ThemePreset>, reduce_motion: bool) -> (Theme, Theme) {
    let (mut light, mut dark) = match preset {
        Some(preset) if preset.is_dark() => (litboard_light_theme(), theme_for_preset(preset)),
        Some(preset) => (theme_for_preset(preset), litboard_dark_theme()),
        None => (litboard_light_theme(), litboard_dark_theme()),
    };
    if reduce_motion { (light.motion, dark.motion) = (0.0, 0.0); }
    (light, dark)
}
