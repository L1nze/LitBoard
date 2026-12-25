//! 先创建可响应的主窗口，后台打开文献库后交给原工作台。

#[path = "startup_recovery.rs"]
mod recovery;
use cpui::{App, AppControl, Ui, Window};
use std::sync::mpsc::{self, Receiver, Sender};
use litboard_app::LitBoardApp;
use std::thread::{self, JoinHandle};
use std::time::Duration;

type OpenResult = Result<Box<LitBoardApp>, String>;

pub(super) struct Startup {
    opening: Option<JoinHandle<OpenResult>>,
    ready: Option<OpenResult>,
    closing: bool,
    pending_drop: Vec<std::path::PathBuf>,
    requests: Option<Receiver<recovery::Prompt>>,
    prompt: Option<recovery::Prompt>,
}

impl Startup {
    /// 启动初始化线程，不阻塞窗口创建。
    #[cfg(test)]
    pub(super) fn start(open: impl FnOnce() -> Result<LitBoardApp, String> + Send + 'static) -> Result<Self, String> {
        Self::start_with_confirmation(move |_| open())
    }

    /// 将恢复确认交给主线程，后台只等待选择。
    pub(super) fn start_with_confirmation(
        open: impl FnOnce(Sender<recovery::Prompt>) -> Result<LitBoardApp, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new().name("open-library".into())
            .spawn(move || open(tx).map(Box::new)).map_err(|e| e.to_string())?;
        Ok(Self { opening: Some(worker), ready: None, closing: false, pending_drop: Vec::new(),
            requests: Some(rx), prompt: None })
    }

    /// 检查损坏状态并等待用户授权。
    pub(super) fn confirm(paths: &litboard_app::data_bootstrap::StartupDataPaths,
        tx: Sender<recovery::Prompt>) -> Result<(), String> {
        recovery::confirm(paths, tx)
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
            Some(Ok(app)) => {
                if !self.pending_drop.is_empty() {
                    let paths = std::mem::take(&mut self.pending_drop);
                    app.state.dispatch(litboard_ui::UiAction::DropLibraryFiles { target: None, paths });
                }
                app.ui(ui);
            }
            Some(Err(err)) => status(ui, err, false),
            None => {
                if let Some(requests) = &self.requests {
                    recovery::show(ui, &mut self.prompt, requests);
                    if self.prompt.is_some() { return; }
                }
                if !self.closing { self.pending_drop.extend_from_slice(ui.dropped_files()); }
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

    /// 避免退出时中断数据库恢复和旧库迁移；加载期取消时按整应用退出保留全部工作区。
    fn close_requested(&mut self, window: Window) -> bool {
        match &mut self.ready {
            Some(Ok(app)) if self.closing => app.close_all_workspaces(),
            Some(Ok(app)) => app.close_requested(window),
            Some(Err(_)) => true,
            None => {
                self.requests = None;
                self.prompt = None;
                self.closing = true;
                false
            }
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

    /// 首窗出现但尚未打开库时，拖放不能丢失。
    #[test]
    fn drop_while_opening_imports_once() {
        use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
        litboard_ui::install_translations();
        let root = tempfile::tempdir().unwrap();
        let pdf = root.path().join("startup.pdf");
        let page = SamplePageSpec::new(595.0, 842.0, &["Early drop"]);
        std::fs::write(&pdf, build_sample_pdf("Early drop", &[page], &[])).unwrap();
        let path = root.path().to_path_buf();
        let (tx, rx) = mpsc::channel();
        let mut startup = Startup::start(move || {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            LitBoardApp::open_library(&path, &path)
        }).unwrap();
        let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
        let mut target = cpui::Offscreen::new(1280.0, 820.0, 1.0).unwrap();
        ctx.input.dropped.push(pdf);
        ctx.frame(&mut target, &mut startup);
        tx.send(()).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while startup.ready.is_none() && std::time::Instant::now() < until {
            ctx.frame(&mut target, &mut startup);
        }
        ctx.frame(&mut target, &mut startup);
        let app = startup.ready.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(app.state.view.visible_papers.len(), 1);
        assert!(app.state.view.status_banner.as_deref().unwrap().contains("新增 1 篇"));
    }

    /// 首窗初始化时暂存目录，到工作台后沿用普通目录导入任务。
    #[test]
    fn folder_drop_while_opening_imports_once() {
        use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
        litboard_ui::install_translations();
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("EarlyFolder");
        let library = root.path().join("library");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&library).unwrap();
        let page = SamplePageSpec::new(595.0, 842.0, &["Early folder paper"]);
        std::fs::write(source.join("paper.pdf"), build_sample_pdf("Early folder paper", &[page], &[])).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut startup = Startup::start(move || {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            LitBoardApp::open_library(&library, &library)
        }).unwrap();
        let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
        let mut target = cpui::Offscreen::new(1280.0, 820.0, 1.0).unwrap();
        ctx.input.dropped.push(source);
        ctx.frame(&mut target, &mut startup);
        tx.send(()).unwrap();
        wait_for_folder_startup(&mut startup, &mut ctx, &mut target);
        let app = startup.ready.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(app.state.view.visible_papers.len(), 1);
        assert_eq!(app.state.view.folders.len(), 1);
        assert_eq!(app.state.view.folders[0].name, "EarlyFolder");
        assert_eq!(app.state.view.folders[0].count, 1);
    }

    /// 等待启动时排队的目录导入结束。
    fn wait_for_folder_startup(startup: &mut Startup, ctx: &mut cpui::Context, target: &mut cpui::Offscreen) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            ctx.frame(target, startup);
            if let Some(Ok(app)) = &startup.ready && !app.state.view.integrations.folder_import_running
                && !app.state.view.visible_papers.is_empty()
            {
                break;
            }
        }
        ctx.frame(target, startup);
    }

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
