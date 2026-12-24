//! 在离屏合成库验证无标签欢迎页的主题、鼠标、按键和文件拖放。
#![forbid(unsafe_code)]

use cpui::accesskit::{Rect, Role};
use cpui::{App, Context, Offscreen, Shortcut, TextScale, Ui};
use litboard_app::AppState;
use litboard_ui::{
    ThemePreset, UiAction, UiLanguage, WorkspaceAction, install_translations, render_workspace, theme_for_preset,
};
use std::path::{Path, PathBuf};

struct WelcomeApp {
    state: AppState,
    actions: Vec<UiAction>,
}

impl App for WelcomeApp {
    /// 捕获界面动作，避免启动本机文件选择框。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.actions.extend(render_workspace(ui, &mut self.state.view));
    }
}

struct Desktop {
    app: WelcomeApp,
    ctx: Context,
    target: Offscreen,
    size: (f32, f32),
}

impl Desktop {
    /// 创建指定主题的离屏窗口并关闭唯一的标签。
    fn open(preset: ThemePreset, language: UiLanguage, size: (f32, f32)) -> Self {
        install_translations();
        let mut state = AppState::with_synthetic_count(8);
        state.view.theme_preset = preset;
        state.view.language = language;
        let tab = state.view.workspace.active().cloned().expect("initial library tab");
        state.dispatch(UiAction::Workspace(WorkspaceAction::Close(tab)));
        assert!(state.view.workspace.active().is_none());
        let mut ctx = Context::new(theme_for_preset(preset));
        ctx.set_text_scale(TextScale::Fixed(1.2));
        let target = Offscreen::new(size.0, size.1, 1.0).expect("offscreen");
        let mut desktop = Self { app: WelcomeApp { state, actions: Vec::new() }, ctx, target, size };
        desktop.frame();
        desktop.frame();
        desktop
    }

    /// 绘制下一帧并保留该帧的动作。
    fn frame(&mut self) {
        self.ctx.frame(&mut self.target, &mut self.app);
    }

    /// 在欢迎页正文查找具有标签的可点击控件。
    fn button(&self, label: &str) -> Option<Rect> {
        self.ctx.accessibility().nodes.iter().find_map(|(_, node)| {
            if node.role() != Role::Button || node.label() != Some(label) { return None; }
            node.bounds().filter(|r| r.y0 > 76.0 && r.x0 > 140.0)
        })
    }

    /// 返回窗口内的完整按钮范围。
    fn visible_button(&self, label: &str) -> Rect {
        let rect = self.button(label).unwrap_or_else(|| panic!("missing {label}"));
        assert!(rect.width() > 0.0 && rect.height() > 0.0
            && rect.x1 <= f64::from(self.size.0) && rect.y1 <= f64::from(self.size.1),
            "clipped {label} at {rect:?}");
        rect
    }

    /// 在欢迎命令中心执行完整的鼠标点击。
    fn click(&mut self, label: &str) {
        let rect = self.visible_button(label);
        self.app.actions.clear();
        self.ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.pressed = false;
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
    }

    /// 按需保存离屏帧，路径仅由测试环境提供。
    fn capture(&self, name: &str) {
        let Some(folder) = std::env::var_os("LITBOARD_WELCOME_SHOTS") else { return };
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).expect("screenshot directory");
        write_png(&self.target, &folder.join(format!("{name}.png")));
    }
}

/// 验证三种主题和短窗口，并核对原有动作。
#[test]
fn welcome_page_actions_and_themes() {
    for (theme, language, size, image, label) in [
        (ThemePreset::LinearLight, UiLanguage::ZhCn, (1440.0, 860.0), "light", "新建文献库标签页"),
        (ThemePreset::ObsidianDark, UiLanguage::EnUs, (1440.0, 860.0), "dark", "New library tab"),
        (ThemePreset::EverforestLight, UiLanguage::ZhCn, (1440.0, 860.0), "green", "新建文献库标签页"),
        (ThemePreset::EverforestLight, UiLanguage::EnUs, (900.0, 480.0), "compact", "New library tab"),
    ] {
        let desktop = Desktop::open(theme, language, size);
        desktop.visible_button(label);
        desktop.capture(image);
    }
    let mut desktop = Desktop::open(ThemePreset::LinearLight, UiLanguage::ZhCn, (1280.0, 760.0));
    verify_commands(&mut desktop);
    verify_drop(&mut desktop);
    verify_reopen_visibility(&mut desktop);
}

/// 验证点击和快捷键发出同样的界面动作。
fn verify_commands(desktop: &mut Desktop) {
    for (label, key, action) in [
        ("新建文献库标签页", Some(Shortcut::command('t')), UiAction::Workspace(WorkspaceAction::NewLibrary)),
        ("导入文件", Some(Shortcut::command('o')), UiAction::RequestImportDialog),
        ("导入文件夹", None, UiAction::RequestImportFolderDialog),
        ("恢复已关闭的标签页或窗口", Some(Shortcut::command('t').shift()), UiAction::Workspace(WorkspaceAction::ReopenClosed)),
    ] {
        desktop.click(label);
        assert!(desktop.app.actions.contains(&action), "click missed {label}");
        if let Some(key) = key {
            desktop.app.actions.clear();
            desktop.ctx.input.push_shortcut(key);
            desktop.frame();
            assert!(desktop.app.actions.contains(&action), "shortcut missed {label}");
        }
    }
}

/// 验证拖到标志区域仍由文献库接收。
fn verify_drop(desktop: &mut Desktop) {
    let paths = vec![PathBuf::from("isolated-sample.pdf"), PathBuf::from("isolated-directory")];
    desktop.ctx.input.pointer = Some((640.0, 345.0));
    desktop.ctx.input.released = false;
    desktop.ctx.input.dropped.clone_from(&paths);
    desktop.frame();
    assert!(desktop.app.actions.contains(&UiAction::DropLibraryFiles { target: None, paths }));
}

/// 分别检查有标签历史、无历史和仅有窗口历史。
fn verify_reopen_visibility(desktop: &mut Desktop) {
    let label = "恢复已关闭的标签页或窗口";
    let state = &mut desktop.app.state;
    state.dispatch(UiAction::Workspace(WorkspaceAction::ReopenClosed));
    let restored = state.view.workspace.active().cloned().expect("reopened library");
    state.view.workspace.close(&restored);
    state.view.mount_library(None);
    desktop.frame();
    assert!(desktop.button(label).is_none());
    desktop.app.state.view.workspace_has_closed_window = true;
    desktop.frame();
    desktop.visible_button(label);
}

/// 保存 CPUI 帧缓冲区的 RGBA 像素。
fn write_png(target: &Offscreen, path: &Path) {
    let snapshot = target.snapshot();
    let file = std::fs::File::create(path).expect("screenshot file");
    let mut encoder = png::Encoder::new(file, snapshot.width, snapshot.height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels: Vec<_> = snapshot.pixels.iter().flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
}
