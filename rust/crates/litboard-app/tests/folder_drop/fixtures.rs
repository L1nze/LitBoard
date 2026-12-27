//! 隔离窗口与合成文档样本。

use cpui::{Context, Offscreen, Shortcut, accesskit::Role};
use litboard_app::LitBoardApp;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_ui::{UiAction, install_translations, litboard_light_theme};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(super) struct Desktop {
    pub(super) app: LitBoardApp,
    pub(super) ctx: Context,
    target: Offscreen,
}

impl Desktop {
    /// 打开隔离桌面应用并初始化离屏渲染环境。
    pub(super) fn open(library: &Path) -> Self {
        install_translations();
        std::fs::create_dir_all(library).unwrap();
        let app = LitBoardApp::open_library(library, library).unwrap();
        Self::with_app(app)
    }

    /// 打开没有预置文献的演示窗口。
    pub(super) fn demo() -> Self {
        install_translations();
        Self::with_app(LitBoardApp::with_synthetic_count(0))
    }

    /// 挂载离屏窗口并完成首帧。
    fn with_app(app: LitBoardApp) -> Self {
        let ctx = Context::new(litboard_light_theme());
        let target = Offscreen::new(1280.0, 820.0, 1.0).unwrap();
        let mut desktop = Self { app, ctx, target };
        desktop.render();
        desktop
    }

    /// 推进多帧离屏渲染刷新界面。
    pub(super) fn render(&mut self) {
        for _ in 0..3 {
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 模拟指定位置拖放文件并等待目录导入结束。
    pub(super) fn drop_at(&mut self, paths: &[PathBuf], point: (f32, f32)) {
        self.ctx.input.pointer = Some(point);
        self.ctx.input.dropped.extend_from_slice(paths);
        self.ctx.frame(&mut self.target, &mut self.app);
        self.wait_for_folder_import();
    }

    /// 推进后台扫描到最终摘要。
    pub(super) fn wait_for_folder_import(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.app.state.view.integrations.folder_import_running && Instant::now() < deadline {
            self.ctx.frame(&mut self.target, &mut self.app);
        }
        assert!(!self.app.state.view.integrations.folder_import_running);
    }

    /// 触发 Ctrl+O 并回传原生对话框选择。
    pub(super) fn choose_import_files(&mut self, paths: Vec<PathBuf>) {
        self.ctx.input.command = true;
        self.ctx.input.push_shortcut(Shortcut::command('o'));
        let result = self.ctx.frame(&mut self.target, &mut self.app);
        let (id, _) = result.file_dialog.expect("import files picker");
        self.ctx.input.command = false;
        self.ctx.input.file_dialog = Some((id, paths));
        self.ctx.frame(&mut self.target, &mut self.app);
        self.render();
    }

    /// 通过无障碍节点获取侧栏指定目录的中心坐标。
    pub(super) fn folder_point(&self, label: &str) -> (f32, f32) {
        let tree = self.ctx.accessibility();
        let rect = tree.nodes.iter()
            .filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
            .filter_map(|(_, n)| n.bounds())
            .find(|r| r.x0 > 42.0 && r.x0 < 320.0)
            .unwrap_or_else(|| panic!("missing sidebar folder: {label}"));
        ((rect.x0 + rect.x1) as f32 / 2.0, (rect.y0 + rect.y1) as f32 / 2.0)
    }

    /// 获取实际表格中位于文献行下方的空白落点。
    pub(super) fn library_blank_point(&self) -> (f32, f32) {
        let tree = self.ctx.accessibility();
        let table = tree.nodes.iter().find_map(|(_, node)| {
            (node.role() == Role::Table).then(|| node.bounds()).flatten()
        }).expect("visible paper table");
        let x = (table.x0 + table.x1) / 2.0;
        let bottom = tree.nodes.iter().filter(|(_, node)| node.role() == Role::Row)
            .filter_map(|(_, node)| node.bounds())
            .filter(|row| row.x0 <= x && x <= row.x1 && row.y0 >= table.y0 && row.y1 <= table.y1)
            .map(|row| row.y1).fold(table.y0, f64::max);
        assert!(bottom > table.y0 && table.y1 - bottom > 30.0, "table {table:?}, last row y={bottom}");
        (x as f32, ((bottom + table.y1) / 2.0) as f32)
    }

    /// 创建顶层文件夹并取回标识。
    pub(super) fn create_folder(&mut self, name: &str) -> String {
        self.app.state.dispatch(UiAction::CreateFolder { name: name.into(), parent_id: String::new() });
        self.app.state.view.folders.iter().find(|f| f.name == name).unwrap().id.clone()
    }
}

/// 写入带指定标题和可检索正文的PDF样本。
pub(super) fn write_pdf(path: &Path, title: &str) {
    let page = SamplePageSpec::new(595.0, 842.0, &[title, "FolderSearchNeedle"]);
    std::fs::write(path, build_sample_pdf(title, &[page], &[])).unwrap();
}

/// 写入带可检索章节正文的EPUB样本。
pub(super) fn write_epub(path: &Path) {
    let bytes = build_sample_epub("Folder ebook", &[SampleEpubChapter {
        id: "ch1".into(),
        title: "Chapter".into(),
        css: String::new(),
        body_html: "<p>FolderEpubNeedle chapter.</p>".into(),
    }]);
    std::fs::write(path, bytes).unwrap();
}
