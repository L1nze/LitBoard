//! 先创建可响应的主窗口，后台打开文献库后交给原工作台。

use cpui::{App, AppControl, Ui, Window};
use litboard_app::LitBoardApp;
use std::thread::{self, JoinHandle};
use std::time::Duration;

type OpenResult = Result<Box<LitBoardApp>, String>;

pub(super) struct Startup {
    opening: Option<JoinHandle<OpenResult>>,
    ready: Option<OpenResult>,
    closing: bool,
}

impl Startup {
    /// 启动初始化线程，不阻塞窗口创建。
    pub(super) fn start(open: impl FnOnce() -> Result<LitBoardApp, String> + Send + 'static) -> Result<Self, String> {
        let worker = thread::Builder::new().name("open-library".into())
            .spawn(move || open().map(Box::new)).map_err(|e| e.to_string())?;
        Ok(Self { opening: Some(worker), ready: None, closing: false })
    }

    /// 只在后台任务结束后接管工作台。
    fn poll(&mut self) {
        if self.opening.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(worker) = self.opening.take()
        {
            self.ready = Some(worker.join().unwrap_or_else(|_| Err("文献库初始化异常".into())));
        }
    }
}

impl App for Startup {
    /// 复用同一个窗口显示启动状态或工作台。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.poll();
        if self.closing && self.ready.is_some() { ui.request_close(); return; }
        match &mut self.ready {
            Some(Ok(app)) => app.ui(ui),
            Some(Err(err)) => status(ui, err, false),
            None => {
                let label = if self.closing { "正在完成初始化，随后退出…" } else { "正在打开文献库…" };
                status(ui, label, true);
                ui.request_repaint_after(Duration::from_millis(16));
            }
        }
    }

    /// 就绪后沿用原有唤醒、深链和退出行为。
    fn update(&mut self, control: &mut AppControl<'_>) {
        if let Some(Ok(app)) = &mut self.ready { app.update(control); }
        else if control.windows().is_empty() { control.quit(); }
    }

    /// 避免退出时中断数据库恢复和旧库迁移。
    fn close_requested(&mut self, window: Window) -> bool {
        match &mut self.ready {
            Some(Ok(app)) => app.close_requested(window),
            Some(Err(_)) => true,
            None => { self.closing = true; false }
        }
    }
}

/// 显示加载状态或错误信息，允许关闭窗口。
fn status(ui: &mut Ui<'_>, message: &str, loading: bool) {
    ui.column().fill().p(12).children(|ui| {
        ui.row().w_fill().items_center().drag_window().children(|ui| {
            ui.text("LitBoard").font_semibold();
            ui.spacer();
            if ui.button("关闭").icon(cpui::IconName::Close).icon_only().ghost().tooltip("关闭").clicked() {
                ui.request_close();
            }
        });
        ui.column().fill().gap(12).center().children(|ui| {
            if loading { ui.spinner(); } else { ui.text("无法打开文献库").font_semibold(); }
            ui.text(message).muted();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// 模拟慢启动，加载未结束时仍能渲染窗口。
    #[test]
    fn window_can_render_while_opening() {
        let (tx, rx) = mpsc::channel();
        let mut startup = Startup::start(move || {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            Err("测试打开失败".into())
        }).unwrap();
        let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
        let mut target = cpui::Offscreen::new(1024.0, 720.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut startup);
        assert!(startup.ready.is_none());
        tx.send(()).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while startup.ready.is_none() && std::time::Instant::now() < until {
            ctx.frame(&mut target, &mut startup);
        }
        assert!(matches!(startup.ready, Some(Err(ref e)) if e == "测试打开失败"));
    }
}
