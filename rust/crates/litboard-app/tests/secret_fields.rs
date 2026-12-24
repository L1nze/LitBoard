//! 隔离凭据库核对首尾提示、复制原值、切换后端和日志保护。

use litboard_app::AppState;
use litboard_platform::ClipboardAction;
use litboard_ui::{IntegrationAction, SettingsAction, UiAction, settings_actions::SecretField};

/// 只观察派发的剪贴板副作用，不访问真实剪贴板。
fn copied(state: &mut AppState, field: SecretField) -> Option<String> {
    let event = state.dispatch(UiAction::Settings(SettingsAction::CopySecret(field)));
    match event.clipboard {
        Some(ClipboardAction::CopyText(value)) => Some(value),
        _ => None,
    }
}

/// 输入一组不同的模拟凭据并保存。
fn populate(state: &mut AppState) {
    let v = &mut state.view.settings;
    v.webdav_password_draft = "wd-unique-pw".into();
    v.s2_key_draft = "s2-independent-23".into();
    v.openalex_key_draft = "ab-private-example-zk".into();
    v.wanfang_key_draft = "万方本地模拟输入尾部".into();
    v.elsevier_key_draft = "abcd".into();
    v.rank_key_draft = "sg-valid-rk".into();
    v.translator_provider = "deepseek".into();
    v.translator_key_draft = "tr-valid-la".into();
    v.providers[0].api_key_draft = "ai-provider-00".into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
}

/// 首尾可辨识，重启后仍可复制完整值；短值不外露。
#[test]
fn masked_previews_and_copy_stay_out_of_logs() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::open_library(dir.path(), dir.path()).unwrap();
    populate(&mut state);
    assert_eq!(state.view.settings.secret_hints[&SecretField::OpenAlex], "·ab·······zk");
    drop(state);
    let mut state = AppState::open_library(dir.path(), dir.path()).unwrap();
    use SecretField::*;
    let ai = Ai(state.view.settings.providers[0].id.clone());
    for (field, expected) in [(ai, "ai-provider-00"), (Translator("deepseek".into()), "tr-valid-la"),
        (SciGreat, "sg-valid-rk"),(SemanticScholar,"s2-independent-23"),(Wanfang,"万方本地模拟输入尾部"),
        (OpenAlex,"ab-private-example-zk"),(WebDav,"wd-unique-pw"),(Elsevier,"abcd")] {
        let hint = &state.view.settings.secret_hints[&field];
        assert_ne!(hint, expected);
        if field == Elsevier { assert!(hint.chars().all(|c| c == '·')); }
        if field == Wanfang { assert_eq!(hint, "·万方·······尾部"); }
        let text = copied(&mut state, field).unwrap();
        assert_eq!(text, expected);
        assert!(!format!("{:?}", state.command_log).contains(&text));
        assert!(!format!("{:?}", state.view.settings).contains(&text));
        assert!(!format!("{:?}", state.view.integrations.enrich).contains(&text));
    }
    assert!(copied(&mut state, EasyScholar).is_none());
    assert!(copied(&mut state, Ai("gone".into())).is_none());
}

/// 切换期刊或翻译服务时未提交的草稿必须写回原服务。
#[test]
fn changes_save_only_the_previous_provider_draft() {
    use SecretField::*;
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.view.settings.rank_key_draft = "sg-original-00".into();
    app.dispatch(UiAction::Settings(SettingsAction::SelectRankProvider("easyscholar".into())));
    assert!(copied(&mut app, EasyScholar).is_none());
    app.view.settings.rank_key_draft = "es-changed-11".into();
    app.dispatch(UiAction::Settings(SettingsAction::SelectRankProvider("scigreat".into())));
    assert_eq!(copied(&mut app, SciGreat).as_deref(), Some("sg-original-00"));
    assert_eq!(copied(&mut app, EasyScholar).as_deref(), Some("es-changed-11"));
    app.view.settings.translator_provider = "deepseek".into();
    app.view.settings.translator_key_draft = "ds-private-02".into();
    app.dispatch(UiAction::Settings(SettingsAction::SelectTranslator("qwen".into())));
    assert!(!app.view.settings.has_translator_key);
    assert!(copied(&mut app, Translator("qwen".into())).is_none());
    app.dispatch(UiAction::Settings(SettingsAction::SelectTranslator("deepseek".into())));
    assert_eq!(copied(&mut app, Translator("deepseek".into())).as_deref(), Some("ds-private-02"));
}

/// 浏览器配对令牌同样不得写入命令历史。
#[test]
fn copy_bridge_token_avoids_command_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let before = app.command_log.len();
    let output = app.dispatch(UiAction::Integration(IntegrationAction::CopyBridgeToken));
    let Some(ClipboardAction::CopyText(token)) = output.clipboard else { panic!("copy missing") };
    assert_eq!(token, app.bridge_manager_mut().token());
    assert_eq!(app.command_log.len(),before);
}

/// 测试面板仅记录动作，不调用系统剪贴板。
struct Inspector {
    view: litboard_ui::UiViewState,
    actions: Vec<UiAction>,
}

impl cpui::App for Inspector {
    /// 绘制设置面板并收集真实点击动作。
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        self.actions.extend(litboard_ui::render_workspace(ui, &mut self.view));
    }
}

/// 已保存的提示和复制图标在空凭据框中均可访问。
#[test]
fn offscreen_copy_uses_the_right_credential() {
    litboard_ui::install_translations();
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    populate(&mut app);
    let mut view = app.view;
    view.settings_open = true;
    view.settings.active_tab = litboard_ui::SettingsTab::Cloud;
    let mut panel = Inspector { view, actions: Vec::new() };
    let mut theme = litboard_ui::litboard_light_theme();
    theme.motion = 0.0;
    let mut ctx = cpui::Context::new(theme);
    let mut target = cpui::Offscreen::new(1280.,820.,1.).unwrap();
    for _ in 0..4 { ctx.frame(&mut target, &mut panel); }
    save_preview(&target);
    let tree = ctx.accessibility();
    assert!(!tree.nodes.iter().any(|(_,n)| n.value() == Some("wd-unique-pw")));
    let rect = tree.nodes.iter().find(|(_,n)| n.label() == Some("复制应用密码"))
        .and_then(|(_,n)| n.bounds()).expect("copy icon");
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32/2.,(rect.y0 + rect.y1) as f32/2.));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut panel);
    ctx.input.released = true;
    ctx.input.down = false;
    ctx.frame(&mut target, &mut panel);
    assert!(panel.actions.contains(&UiAction::Settings(SettingsAction::CopySecret(SecretField::WebDav))));
}

/// 按需导出仅含模拟凭据的离屏截图。
fn save_preview(target: &cpui::Offscreen) {
    let Some(file) = std::env::var_os("LITBOARD_TEST_SECRET_PREVIEW") else { return };
    let snap = target.snapshot();
    let mut encoder = png::Encoder::new(std::fs::File::create(file).unwrap(), snap.width, snap.height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]
    }).collect();
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
}
