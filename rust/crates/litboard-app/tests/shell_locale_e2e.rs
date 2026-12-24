//! 通过同一合成会话验证全局入口、设置和危险确认的中英文离屏展示。
#![forbid(unsafe_code)]

use cpui::{Context, Key, Offscreen, accesskit::Rect};
use litboard_app::LitBoardApp;
use litboard_ui::{JsonRestorePrompt, SettingsAction, SettingsTab, SyncDialogMode, UiAction, UiLanguage, install_translations, litboard_light_theme};
use litboard_ui::settings_state::{ZoteroReportRow, ZoteroReportView};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Session {
    app: LitBoardApp,
    ctx: Context,
    canvas: Offscreen,
    time: Instant,
}

impl Session {
    /// 在指定时钟下渲染一帧。
    fn frame(&mut self) {
        self.time += Duration::from_millis(200);
        self.ctx.input.time = Some(self.time);
        self.ctx.frame(&mut self.canvas, &mut self.app);
    }

    /// 获取可见且未越界的操作按钮。
    fn button(&self, label: &str) -> Rect {
        self.ctx.accessibility().nodes.into_iter().filter_map(|(_, node)| {
            (node.label() == Some(label)).then(|| node.bounds()).flatten()
        }).find(|r| r.x0 >= 0. && r.y0 >= 0. && r.x1 <= 1370. && r.y1 <= 870. && r.x1 > r.x0 && r.y1 > r.y0)
            .unwrap_or_else(|| panic!("Missing on-screen button: {label}"))
    }

    /// 点击指定控件的离屏中心点。
    fn click(&mut self, label: &str) {
        let r = self.button(label);
        self.ctx.input.pointer = Some((((r.x0 + r.x1) / 2.) as f32, ((r.y0 + r.y1) / 2.) as f32));
        self.ctx.input.down = true;
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.pressed = false;
        self.ctx.input.released = true;
        self.frame();
        self.ctx.input.released = false;
        self.ctx.input.pointer = None;
    }

    /// 收起首层浮窗并推进离屏动画。
    fn escape(&mut self) {
        self.ctx.input.push_key(Key::Escape);
        self.frame();
        self.frame();
        self.frame();
    }

    /// 滚动到设置长页下方，核对目标文字在可视区内。
    fn reveal_setting(&mut self, text: &str) {
        self.ctx.input.pointer = Some((684., 353.));
        for _ in 0..25 {
            let visible = self.ctx.accessibility().nodes.iter().any(|(_, node)| {
                (node.label() == Some(text) || node.value() == Some(text))
                    && node.bounds().is_some_and(|r| r.y0 >= 235. && r.y1 <= 655. && r.x0 >= 375. && r.x1 <= 995.)
            });
            if visible {
                self.ctx.input.pointer = None;
                return;
            }
            self.ctx.input.scroll = 180.;
            self.frame();
            self.ctx.input.scroll = 0.;
            self.frame();
        }
        panic!("Missing visible setting: {text}");
    }

    /// 渲染稳定帧并保存原始像素。
    fn capture(&mut self, name: &str, lang: UiLanguage) {
        self.frame();
        self.frame();
        self.frame();
        let Some(folder) = std::env::var_os("LITBOARD_LOCALE_EVIDENCE") else { return };
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let image = self.canvas.snapshot();
        let file = std::fs::File::create(folder.join(format!("{name}-{}.png", lang.tag()))).unwrap();
        let mut encoder = png::Encoder::new(file, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        let pixels: Vec<_> = image.pixels.iter().flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    }
}

/// 验证左轨打开新增，保留中文草稿并关闭。
fn add_flow(session: &mut Session, lang: UiLanguage) {
    session.capture("library", lang);
    session.button(label(lang, "导入文献文件", "Import files"));
    session.click(label(lang, "添加", "Add"));
    assert!(session.app.state.view.add_dialog_open);
    session.app.state.view.add_draft.title = "合成文献题名".into();
    session.capture("add-paper", lang);
    session.button(label(lang, "添加到文献库", "Add to library"));
    session.click(label(lang, "取消", "Cancel"));
    assert!(!session.app.state.view.add_dialog_open);
    assert_eq!(session.app.state.view.add_draft.title, "合成文献题名");
    session.app.state.view.gov.shortcuts_open = true;
    session.capture("shortcuts", lang);
    session.button(label(lang, "关闭", "Close"));
    session.escape();
    assert!(!session.app.state.view.gov.shortcuts_open);
}

/// 覆盖设置入口和含原始 Zotero 明细的报告。
fn settings_flow(session: &mut Session, lang: UiLanguage) {
    session.app.state.view.settings_open = true;
    for (tab, name) in [(SettingsTab::Prefs, "prefs"), (SettingsTab::Cloud, "cloud"), (SettingsTab::Integrations, "services")] {
        session.app.state.view.settings.active_tab = tab;
        session.capture(name, lang);
        let obsolete = label(lang, "立即保存", "Save now");
        assert!(!session.ctx.accessibility().nodes.iter().any(|(_, node)| {
            node.role() == cpui::accesskit::Role::Button && node.label() == Some(obsolete)
        }));
        session.button(label(lang, "关闭", "Close"));
    }
    session.reveal_setting(label(lang, "检索与元数据服务", "Search and metadata services"));
    session.capture("services-details", lang);
    let settings = &mut session.app.state.view.settings;
    settings.active_tab = SettingsTab::Storage;
    settings.zotero_report_open = true;
    settings.zotero_report = Some(ZoteroReportView {
        operation: "cloud-migration".into(), status: "partial".into(), counts: vec![("missing".into(), 1)],
        rows: vec![ZoteroReportRow {
            category: "missing".into(), entity: "attachment".into(), key: "附件原名.pdf".into(),
            parent_key: "PAPER123".into(), detail: "服务方原始说明".into(),
        }],
    });
    session.capture("zotero", lang);
    session.reveal_setting("服务方原始说明");
    session.capture("zotero-details", lang);
    session.button(label(lang, "保存 JSON 报告", "Save JSON report"));
    session.escape();
    assert!(!session.app.state.view.settings_open);
}

/// 切换语言后核对安全按钮，取消而不触发写入。
fn confirmation_flow(session: &mut Session, lang: UiLanguage) {
    let view = &mut session.app.state.view;
    view.sync_dialogs.remote_plan_open = true;
    view.sync_dialogs.mode = SyncDialogMode::Mirror;
    view.sync_dialogs.mirror_extras = vec!["本机附件原名.pdf".into()];
    session.capture("mirror", lang);
    session.button(label(lang, "应用选择并后台同步", "Apply and sync in background"));
    assert!(!session.app.state.view.sync_dialogs.mirror_confirm);
    session.escape();
    assert!(!session.app.state.view.sync_dialogs.remote_plan_open);
    session.app.state.view.restore_json_prompt = Some(JsonRestorePrompt {
        path: "隔离备份.json".into(), incoming: 3, current: 1,
    });
    session.capture("restore", lang);
    session.button(label(lang, "替换并恢复", "Replace and restore"));
    session.click(label(lang, "取消", "Cancel"));
    assert!(session.app.state.view.restore_json_prompt.is_none());
}

/// 选择本轮预期的界面标签。
fn label(lang: UiLanguage, zh: &'static str, en: &'static str) -> &'static str {
    if lang == UiLanguage::EnUs { en } else { zh }
}

/// 同一合成会话覆盖中文、英文和切回中文。
#[test]
fn shell_locale_switch_and_offscreen_click() {
    install_translations();
    let mut session = Session {
        app: LitBoardApp::with_synthetic_count(0),
        ctx: Context::new(litboard_light_theme()),
        canvas: Offscreen::new(1370., 870., 1.).unwrap(),
        time: Instant::now(),
    };
    for lang in [UiLanguage::ZhCn, UiLanguage::EnUs] {
        let effects = session.app.state.dispatch(UiAction::Settings(SettingsAction::SelectLanguageId(lang.tag().into())));
        assert_eq!(effects.language, Some(lang));
        cpui::i18n::set_language(lang.tag());
        add_flow(&mut session, lang);
        settings_flow(&mut session, lang);
        confirmation_flow(&mut session, lang);
    }
    session.app.state.dispatch(UiAction::Settings(SettingsAction::SelectLanguageId("zh-CN".into())));
    cpui::i18n::set_language("zh-CN");
    assert_eq!(session.app.state.view.language, UiLanguage::ZhCn);
    session.frame();
    session.button("添加");
}
