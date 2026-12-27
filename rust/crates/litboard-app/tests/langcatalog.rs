//! 同一合成会话的文献库双语切换与离屏点击。
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use cpui::{Context, Key, Offscreen, accesskit::Rect};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_ui::{BulkField, GovAction, PaperBatchChange, UiAction, UiLanguage, install_translations, litboard_light_theme};
use serde_json::json;

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    _root: tempfile::TempDir,
}

impl Desktop {
    /// 准备含同名界面文字的合成文献。
    fn new() -> Self {
        Self::with_abstract("删除")
    }

    /// 创建使用指定摘要的隔离工作区。
    fn with_abstract(abstract_text: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut service = WorkspaceService::open(root.path(), root.path()).unwrap();
        service.replace_all(serde_json::from_value(json!({
            "folders":[{"id":"root", "name":"整理目录"}],
            "papers":[{"id":"a", "title":"论文标题", "abstract":abstract_text, "tags":["添加标签"],
                "folderIds":["root"], "year":2024, "authors":["作者甲"]}]
        })).unwrap()).unwrap();
        drop(service);
        install_translations();
        let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
        app.state.view.right_sidebar_collapsed = false;
        let id = app.state.view.visible_papers[0].id.clone();
        app.state.dispatch(UiAction::SelectPaper(Some(id.clone())));
        app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(id)));
        Self { app, ctx: Context::new(litboard_light_theme()),
            target: Offscreen::new(1440., 900., 1.).unwrap(), _root: root }
    }

    /// 推进布局及弹层状态。
    fn render(&mut self) {
        let start = self.ctx.input.time.unwrap_or_else(Instant::now);
        for pass in 1..=4 {
            self.ctx.input.time = Some(start + Duration::from_millis(pass * 400));
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 切换语言并验证真实控件和正文。
    fn show(&mut self, lang: UiLanguage, texts: &[&str]) {
        self.app.state.dispatch(UiAction::SetLanguage(lang));
        self.render();
        for text in texts { self.rect(text); }
    }

    /// 定位屏幕内的可读元素。
    fn rect(&self, text: &str) -> Rect {
        let tree = self.ctx.accessibility();
        tree.nodes.iter().map(|(_, n)| n)
            .filter(|n| n.label() == Some(text) || n.value() == Some(text))
            .filter_map(|n| n.bounds())
            .find(|r| r.width() > 0. && r.height() > 0. && r.x0 >= 0. && r.x1 <= 1440. && r.y0 >= 0. && r.y1 <= 900.)
            .unwrap_or_else(|| panic!("missing visible text: {text}"))
    }

    /// 按下并释放离屏按钮。
    fn click(&mut self, label: &str) {
        let rect = self.rect(label);
        let input = &mut self.ctx.input;
        input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
        input.pressed = true;
        input.down = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.pressed = false;
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.released = false;
        self.render();
    }

    /// 从真实控件打开右键菜单。
    fn context_menu(&mut self, label: &str) {
        let rect = self.rect(label);
        self.ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
        self.ctx.input.secondary = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.secondary = false;
        self.render();
    }
}

/// 切换语言后仍可从批量栏打开编辑表单。
#[test]
fn catalog_switch_and_click() {
    let mut ui = Desktop::new();
    ui.show(UiLanguage::ZhCn, &["文献库", "标题", "批量编辑", "管理归类", "论文标题", "整理目录"]);
    ui.show(UiLanguage::EnUs, &["Library", "Title", "Bulk edit", "Manage folders", "论文标题", "整理目录"]);
    ui.click("Bulk edit");
    assert!(ui.app.state.view.gov.bulk_edit_open);
    ui.rect("Preview changes");
    ui.rect("Clear field");
    ui.show(UiLanguage::ZhCn, &["预览影响", "明确清空"]);
    ui.click("取消");
    assert!(!ui.app.state.view.gov.bulk_edit_open);
    let paper = &ui.app.state.view.visible_papers[0];
    assert_eq!(paper.abstract_text, "删除");
    assert_eq!(paper.tags, ["添加标签"]);
}

/// 预览原文与清空提示，取消时保留原记录。
#[test]
fn catalog_preview_preserves_values() {
    let mut ui = Desktop::new();
    ui.show(UiLanguage::EnUs, &["Bulk edit"]);
    let id = ui.app.state.view.visible_papers[0].id.clone();
    let change = PaperBatchChange::Edit([(BulkField::Abstract, String::new())].into());
    ui.app.state.dispatch(UiAction::Governance(GovAction::ReviewPaperChange { ids: vec![id], change }));
    ui.render();
    let review = ui.app.state.view.gov.paper_batch_review.as_ref().unwrap();
    assert_eq!(review.summary, "1 / 1 papers will change. Clear Abstract.");
    assert_eq!(review.distribution, ["Abstract: 删除 ×1"]);
    ui.rect("Apply changes");
    ui.click("Cancel");
    assert!(ui.app.state.view.gov.paper_batch_review.is_none());
    assert_eq!(ui.app.state.view.visible_papers[0].abstract_text, "删除");
}

/// 双语查询预览保留原始表达式。
#[test]
fn catalog_query_preview() {
    let mut ui = Desktop::new();
    let gov = &mut ui.app.state.view.gov;
    gov.query_builder_open = true;
    gov.query_rows = vec![litboard_ui::QueryCondRow { value: "论文标题".into(), ..Default::default() }];
    ui.show(UiLanguage::ZhCn, &["实时表达式预览", "应用到搜索框", "title:论文标题"]);
    ui.show(UiLanguage::EnUs, &["Query preview", "Apply to search", "title:论文标题"]);
    ui.click("Apply to search");
    assert_eq!(ui.app.state.view.search_query, "title:论文标题");
}

/// 文献、目录与内置视图的导出菜单可切换语种。
#[test]
fn scoped_export_menus_follow_ui_language() {
    let mut ui = Desktop::new();
    for (lang, scope, names) in [
        (UiLanguage::ZhCn, "全部文献", ["导出 BibTeX…", "导出 RIS…", "导出 PDF…"]),
        (UiLanguage::EnUs, "All papers", ["Export BibTeX…", "Export RIS…", "Export PDFs…"]),
    ] {
        ui.show(lang, &[scope]);
        for entry in ["论文标题", "整理目录", scope] {
            ui.context_menu(entry);
            for name in names { ui.rect(name); }
            ui.ctx.input.push_key(Key::Escape);
            ui.render();
        }
    }
}

/// 快捷详情抽屉的阅读操作和空摘要随语种变化。
#[test]
fn detail_drawer_localizes_reader_action_and_empty_abstract() {
    let mut ui = Desktop::with_abstract("");
    ui.app.state.dispatch(UiAction::ToggleDetailDrawer(true));
    ui.show(UiLanguage::ZhCn, &["打开阅读", "暂无摘要"]);
    ui.show(UiLanguage::EnUs, &["Open in reader", "No abstract"]);
}

/// 切换语种不能绕过整库清空确认，取消后清除输入。
#[test]
fn clear_all_keeps_confirmation_across_languages() {
    let mut ui = Desktop::new();
    ui.app.state.view.gov.clear_all_open = true;
    ui.app.state.view.gov.clear_all_confirm_text = "Clear".into();
    ui.show(UiLanguage::ZhCn, &["确认清空全部数据"]);
    ui.show(UiLanguage::EnUs, &["Type 清空 to confirm.", "Confirm deletion of all data"]);
    ui.click("Confirm deletion of all data");
    assert!(ui.app.state.view.gov.clear_all_open);
    assert_eq!(ui.app.state.view.gov.clear_all_confirm_text, "Clear");
    ui.app.state.view.gov.clear_all_confirm_text = "清空".into();
    ui.show(UiLanguage::ZhCn, &["取消"]);
    ui.click("取消");
    assert!(!ui.app.state.view.gov.clear_all_open);
    assert!(ui.app.state.view.gov.clear_all_confirm_text.is_empty());
    let root = ui._root.path();
    let store = WorkspaceService::open(root, root).unwrap();
    assert_eq!(store.workspace().papers.len(), 1);
    assert_eq!(store.workspace().papers[0].title, "论文标题");
}
