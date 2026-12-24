//! 验证退出确认显示具体数据，并优先返回保留修改。
#![forbid(unsafe_code)]

use cpui::{App, Context, Key, Offscreen, Ui};
use litboard_ui::{UiAction, UiLanguage, UiViewState, litboard_light_theme, render_workspace};

#[derive(Default)]
struct PromptApp {
    view: UiViewState,
    actions: Vec<UiAction>,
}

impl App for PromptApp {
    /// 收集动作而不关闭实际窗口。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.actions.extend(render_workspace(ui, &mut self.view));
    }
}

/// 定位对话框的标题、正文或按钮。
fn has_text(ctx: &Context, text: &str) -> bool {
    ctx.accessibility().nodes.iter().any(|(_, node)| {
        node.label().is_some_and(|label| label.contains(text))
            || node.value().is_some_and(|value| value.contains(text))
    })
}

/// 保存失败应显示受影响对象，Enter 默认返回。
#[test]
fn close_prompt_explains_failed_note_and_defaults_to_keep() {
    let mut app = PromptApp::default();
    app.view.language = UiLanguage::ZhCn;
    app.view.close_confirm_open = true;
    app.view.close_notice = Some("窗口 2 · 未能保存笔记《实验复现》\n请返回后重试。".into());
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(1100.0, 640.0, 1.0).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    assert!(has_text(&ctx, "自动保存遇到问题"));
    assert!(has_text(&ctx, "窗口 2 · 未能保存笔记《实验复现》"));
    assert!(has_text(&ctx, "返回并保留修改"));
    assert!(has_text(&ctx, "放弃并退出"));
    ctx.input.push_key(Key::Enter);
    ctx.frame(&mut target, &mut app);
    assert!(app.actions.contains(&UiAction::CancelQuit));
    assert!(!app.actions.contains(&UiAction::ConfirmQuit));
}

/// 后台任务与演示修改应显示不同的原因。
#[test]
fn close_prompt_distinguishes_tasks_and_demo_changes() {
    let mut app = PromptApp::default();
    app.view.language = UiLanguage::EnUs;
    app.view.close_confirm_open = true;
    let mut ctx = Context::new(litboard_light_theme());
    let mut target = Offscreen::new(1100.0, 640.0, 1.0).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    assert!(has_text(&ctx, "Background tasks are running"));
    assert!(has_text(&ctx, "Go back and wait"));
    assert!(!has_text(&ctx, "Discard and quit"));
    app.view.demo_mode = true;
    app.view.close_notice = Some("Demo changes last for this session.".into());
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    assert!(has_text(&ctx, "Demo session"));
    assert!(has_text(&ctx, "Demo changes last for this session."));
    assert!(has_text(&ctx, "Go back and keep changes"));
}
