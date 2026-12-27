//! 用隔离桌面配置和离屏像素验证主题一致性。
#![forbid(unsafe_code)]

use cpui::{App, Appearance, Color, Context, Font, Offscreen, Ui};
use cpui::accesskit::{Rect, Role};
use litboard_app::LitBoardApp;
use litboard_app::app_settings::{AppSettings, load_settings, save_settings_atomic};
use litboard_ui::{ThemePreset, UiAppearance, UiPalette, install_translations, litboard_dark_theme, theme_for_preset};
use std::path::Path;
use std::time::{Duration, Instant};

#[path = "theme_consistency/detail.rs"]
mod detail;
#[path = "theme_consistency/motion.rs"]
mod motion;

struct ProbedApp {
    inner: LitBoardApp,
    background: Color,
    files_heading_width: f32,
}

struct Loading;

impl App for Loading {
    /// 先出一帧启动界面，复现已上屏窗口的主题过渡。
    fn ui(&mut self, ui: &mut Ui<'_>) { ui.text("Loading"); }
}

impl App for ProbedApp {
    /// 记录真实桌面渲染使用的 CPUI 颜色。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.inner.ui(ui);
        self.background = ui.theme().background;
        self.files_heading_width = ui.font_system()
            .measure(Font::ui(ui.theme().font_size_sm), "Files");
    }
}

struct Desktop {
    app: ProbedApp,
    ctx: Context,
    target: Offscreen,
    size: (f32, f32),
}

impl Desktop {
    /// 从实际配置文件打开隔离库。
    fn open(dir: &Path, system_dark: bool) -> Self {
        install_translations();
        let app = LitBoardApp::open_library(dir, dir).unwrap();
        Self::with_app(app, (1600.0, 900.0), system_dark)
    }

    /// 建立有预先上屏背景的隔离桌面。
    fn with_app(inner: LitBoardApp, size: (f32, f32), system_dark: bool) -> Self {
        let app = ProbedApp {
            inner, background: Color::hex(0), files_heading_width: 0.0,
        };
        let mut ctx = Context::new(litboard_dark_theme());
        ctx.set_appearance(if system_dark { Appearance::Dark } else { Appearance::Light });
        ctx.set_system_dark(system_dark);
        ctx.set_themes(theme_for_preset(ThemePreset::LinearLight), litboard_dark_theme());
        let mut target = Offscreen::new(size.0, size.1, 1.0).unwrap();
        ctx.input.time = Some(Instant::now());
        ctx.frame(&mut target, &mut Loading);
        let mut desk = Self { app, ctx, target, size };
        desk.render();
        desk
    }

    /// 推进桌面首帧和主题过渡。
    fn render(&mut self) {
        let start = self.ctx.input.time.unwrap_or_else(Instant::now);
        for pass in 1..=3 {
            self.ctx.input.time = Some(start + Duration::from_millis(pass * 500));
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 核对实际控件主题与标题栏像素同源。
    fn check_paint(&self, preset: ThemePreset) {
        assert_eq!(self.app.background, theme_for_preset(preset).background, "CPUI background");
        let snapshot = self.target.snapshot();
        let pixel = snapshot.pixels[(10 * snapshot.width + 700) as usize] & 0x00ff_ffff;
        let c = UiPalette::for_preset(preset).shell_bg;
        let channels = [c.r, c.g, c.b].map(|channel| (channel * 255.0).round() as u32);
        let expected = (channels[0] << 16) | (channels[1] << 8) | channels[2];
        assert_eq!(pixel, expected, "titlebar pixel for {preset:?}");
    }

    /// 校验顶栏主题按钮的无障碍提示。
    fn check_topbar_name(&self, name: &str) {
        let tree = self.ctx.accessibility();
        let button = tree.nodes.iter().map(|(_, n)| n)
            .find(|node| node.role() == Role::Button && node.label() == Some("主题")).unwrap();
        assert_eq!(button.description(), Some(format!("切换主题（当前：{name}）").as_str()));
    }

    /// 获取文本、按钮或菜单选项的位置。
    fn bounds(&self, text: &str) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| node.value() == Some(text) || node.label() == Some(text))
            .find_map(|node| node.bounds()).unwrap_or_else(|| panic!("missing {text}"))
    }

    /// 在控件中心完成一次正常鼠标点击。
    fn click(&mut self, rect: Rect) {
        let _ = self.click_capture(rect);
    }

    /// 获取点击触发的剪贴板文本。
    fn click_capture(&mut self, rect: Rect) -> Option<String> {
        self.ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.pressed = false;
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        let released = self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.released = false;
        self.render();
        released.clipboard
    }

    /// 从设置按钮进入偏好页。
    fn open_preferences(&mut self) {
        self.click(self.bounds("设置"));
        assert!(self.app.inner.state.view.settings_open);
        self.click(self.bounds("偏好"));
    }

    /// 选中偏好下拉中的主题并收起对话框。
    fn choose_theme(&mut self, active: &str, next: &str) {
        self.open_preferences();
        self.click(self.bounds(active));
        self.click(self.bounds(next));
        self.click(self.bounds("关闭"));
        assert!(!self.app.inner.state.view.settings_open);
    }

    /// 将最终画面保存到指定证据目录。
    fn capture(&self, name: &str) {
        let Some(dir) = std::env::var_os("LITBOARD_THEME_SHOTS") else { return };
        let path = std::path::PathBuf::from(dir).join(format!("{name}.png"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let snap = self.target.snapshot();
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), snap.width, snap.height);
        encoder.set_color(png::ColorType::Rgba);
        let rgba: Vec<_> = snap.pixels.iter()
            .flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
}

/// 创建与用户重启配置一致的实际设置文件。
fn write_preferences(dir: &Path, theme: &str, appearance: &str) {
    let settings = AppSettings {
        theme_preset: theme.into(), appearance: appearance.into(), language: "zh-CN".into(),
        ..AppSettings::default()
    };
    save_settings_atomic(dir, &settings).unwrap();
}

/// 从深色窗口重启后仍保持显式的森林浅色。
#[test]
fn saved_everforest_survives_initial_dark_frame() {
    let dir = tempfile::tempdir().unwrap();
    write_preferences(dir.path(), "light-everforest", "light");
    let desk = Desktop::open(dir.path(), true);
    let view = &desk.app.inner.state.view;
    assert_eq!(view.settings.theme_id, "light-everforest");
    assert_eq!(view.theme_preset, ThemePreset::EverforestLight);
    desk.check_paint(ThemePreset::EverforestLight);
    desk.check_topbar_name("林雾森林");
}

/// 默认浅色及偏好统一显示林雾森林。
#[test]
fn new_library_defaults_to_everforest_in_paint_and_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desktop::open(dir.path(), true);
    let view = &desk.app.inner.state.view;
    assert_eq!(view.settings.theme_id, "light-everforest");
    assert_eq!(view.theme_preset, ThemePreset::EverforestLight);
    assert_eq!(view.appearance, UiAppearance::Light);
    desk.check_paint(ThemePreset::EverforestLight);
    desk.check_topbar_name("林雾森林");
    desk.capture("default-everforest");
    let theme = desk.bounds("主题");
    desk.ctx.input.pointer = Some((((theme.x0 + theme.x1) / 2.0) as f32, ((theme.y0 + theme.y1) / 2.0) as f32));
    desk.render();
    desk.capture("default-everforest-topbar");
    desk.open_preferences();
    desk.bounds("林雾森林");
    desk.capture("default-everforest-preferences");
}

/// 固定主题优先于配置中遗留的反色外观。
#[test]
fn fixed_themes_keep_their_own_colors_with_stale_appearance() {
    for (preset, stale, system_dark) in [
        (ThemePreset::LinearLight, "dark", true),
        (ThemePreset::TokyoNight, "light", false),
        (ThemePreset::RosePineDawn, "dark", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_preferences(dir.path(), preset.theme_id(), stale);
        let desk = Desktop::open(dir.path(), system_dark);
        let view = &desk.app.inner.state.view;
        assert_eq!(view.settings.theme_id, preset.theme_id());
        assert_eq!(view.theme_preset, preset);
        assert_eq!(view.appearance, if preset.is_dark() { UiAppearance::Dark } else { UiAppearance::Light });
        desk.check_paint(preset);
        desk.check_topbar_name(preset.label());
    }
}

/// 跟随系统时根据真实深浅切换且保留自动选择。
#[test]
fn automatic_theme_follows_system_changes_without_overwriting_auto() {
    let dir = tempfile::tempdir().unwrap();
    write_preferences(dir.path(), "auto", "dark");
    let mut desk = Desktop::open(dir.path(), true);
    for dark in [true, false, true] {
        desk.ctx.set_system_dark(dark);
        desk.render();
        let preset = if dark { ThemePreset::ObsidianDark } else { ThemePreset::EverforestLight };
        assert_eq!(desk.ctx.appearance(), Appearance::System);
        assert_eq!(desk.app.inner.state.view.settings.theme_id, "auto");
        assert_eq!(desk.app.inner.state.view.theme_preset, preset);
        desk.check_paint(preset);
        desk.check_topbar_name(preset.label());
    }
}

/// 双向点击更新顶栏与偏好，重开后保持选择。
#[test]
fn preferences_and_topbar_share_the_saved_choice() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desktop::open(dir.path(), false);
    desk.choose_theme("林雾森林", "极简浅白");
    desk.check_topbar_name("极简浅白");
    desk.check_paint(ThemePreset::LinearLight);
    assert_eq!(load_settings(dir.path(), dir.path()).theme_preset, "light-linear");
    desk.click(desk.bounds("主题"));
    let next = ThemePreset::LinearLight.next();
    assert_ne!(next, ThemePreset::LinearLight);
    assert_eq!(desk.app.inner.state.view.settings.theme_id, next.theme_id());
    desk.check_topbar_name(next.label());
    desk.open_preferences();
    desk.bounds(next.label());
    desk.click(desk.bounds("关闭"));
    assert_eq!(load_settings(dir.path(), dir.path()).theme_preset, next.theme_id());
    drop(desk);
    let mut desk = Desktop::open(dir.path(), !next.is_dark());
    desk.check_topbar_name(next.label());
    desk.check_paint(next);
    desk.click(desk.bounds("新建文献库标签页"));
    assert_eq!(desk.app.inner.state.view.workspace.focused_tabs().len(), 2);
    desk.check_topbar_name(next.label());
    desk.check_paint(next);
}

/// 验证原生选择主题所用的窗口启动配置。
#[test]
fn native_window_options_use_the_saved_theme_pair() {
    use litboard_platform::WindowConfig;
    let config = WindowConfig::default();
    let default = LitBoardApp::window_options(&config);
    assert_eq!(default.appearance, Appearance::Light);
    assert_eq!(default.themes.0.background, theme_for_preset(ThemePreset::EverforestLight).background);
    let linear = LitBoardApp::window_options_for_theme(&config, "light-linear");
    assert_eq!(linear.appearance, Appearance::Light);
    assert_eq!(linear.themes.0.background, theme_for_preset(ThemePreset::LinearLight).background);
    let night = LitBoardApp::window_options_for_theme(&config, "dark-tokyonight");
    assert_eq!(night.appearance, Appearance::Dark);
    assert_eq!(night.themes.1.background, theme_for_preset(ThemePreset::TokyoNight).background);
    let automatic = LitBoardApp::window_options_for_theme(&config, "auto");
    assert_eq!(automatic.appearance, Appearance::System);
    assert_eq!(automatic.themes.0.background, default.themes.0.background);
}
