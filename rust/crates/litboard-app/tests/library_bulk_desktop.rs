//! 离屏文献右键和冻结批量操作回归。

use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use litboard_ui::{GovAction, PaperBatchChange, UiAction, litboard_light_theme};
use serde_json::json;
use tempfile::TempDir;

struct Desktop {
    dir: TempDir,
    app: LitBoardApp,
    context: Context,
    target: Offscreen,
}

impl Desktop {
    /// 在合成文献库初始化离屏界面。
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut service = WorkspaceService::open(dir.path(), dir.path()).unwrap();
        service.replace_all(serde_json::from_value(json!({"papers": [
            {"id":"alpha", "title":"Synthetic Alpha"},
            {"id":"beta", "title":"Synthetic Beta"},
            {"id":"gamma", "title":"Synthetic Gamma"}
        ]})).unwrap()).unwrap();
        let mut desktop = Self {
            app: LitBoardApp::open_library(dir.path(), dir.path()).unwrap(),
            dir,
            context: Context::new(litboard_light_theme()),
            target: Offscreen::new(1480., 900., 1.).unwrap(),
        };
        desktop.render();
        desktop
    }

    /// 提供未选中文献的本地、缺文件与云端子行。
    fn seed_attachments(&mut self) {
        let mut library = WorkspaceService::open(self.dir.path(), self.dir.path()).unwrap();
        let mut paper = library.workspace().papers.iter().find(|paper| paper.id.as_str() == "gamma").unwrap().clone();
        let local = self.dir.path().join("local.csv");
        std::fs::write(&local, "synthetic,csv").unwrap();
        paper.attachments = serde_json::from_value(json!([
            {"id":"local", "fileName":"Local fixture.csv", "kind":"supp", "path":local},
            {"id":"missing", "fileName":"Missing fixture.csv", "kind":"supp", "path":self.dir.path().join("missing.csv")},
            {"id":"cloud", "fileName":"Remote fixture.csv", "kind":"supp", "cloudName":"cloud.csv"}
        ])).unwrap();
        library.upsert_paper(paper);
        library.save_incremental().unwrap().into_result().unwrap();
        self.app = LitBoardApp::open_library(self.dir.path(), self.dir.path()).unwrap();
        self.render();
    }

    /// 运行一帧交互并更新访问树。
    fn frame(&mut self) {
        self.context.frame(&mut self.target, &mut self.app);
    }

    /// 让离屏弹层在下一帧可用。
    fn render(&mut self) {
        for _ in 0..3 {
            self.frame();
        }
    }

    /// 将鼠标放到指定可访问控件。
    fn point(&mut self, label: &str) {
        let tree = self.context.accessibility();
        let rect = tree.nodes.iter().filter(|(_, node)| {
            node.label() == Some(label) || node.value() == Some(label)
        }).filter_map(|(_, node)| node.bounds()).find(|rect| {
            rect.x1 > rect.x0 && rect.y1 > rect.y0
        }).unwrap_or_else(|| panic!("missing control {label}"));
        self.context.input.pointer = Some((((rect.x0 + rect.x1) / 2.) as f32, ((rect.y0 + rect.y1) / 2.) as f32));
    }

    /// 使用真实鼠标点击并传递修饰键。
    fn click(&mut self, label: &str, ctrl: bool) {
        self.point(label);
        self.context.input.command = ctrl;
        self.context.input.pressed = true;
        self.context.input.down = true;
        self.frame();
        self.context.input.down = false;
        self.context.input.released = true;
        self.frame();
        self.context.input.command = false;
        self.render();
    }

    /// 使用真实右键打开文献菜单。
    fn right_click(&mut self, label: &str) {
        self.point(label);
        self.context.input.secondary = true;
        self.frame();
        self.render();
    }

    /// 重开库读取磁盘中的文献状态。
    fn papers(&self) -> Vec<PaperSnapshot> {
        WorkspaceService::open(self.dir.path(), self.dir.path()).unwrap().workspace().papers.clone()
    }

    /// 读取已持久化的在读文献 ID。
    fn reading(&self) -> Vec<String> {
        self.papers().into_iter().filter(|paper| paper.status == "reading")
            .map(|paper| paper.id.to_string()).collect()
    }

    /// 从真实主行操作形成两篇文献的选区。
    fn select_pair(&mut self) {
        self.click("Synthetic Alpha", false);
        self.click("Synthetic Beta", true);
        assert_eq!(self.app.state.view.gov.checked_ids.len(), 2);
    }
}

/// 右击选中行时两篇文献均应改变状态。
#[test]
fn right_click_checked_row_updates_the_whole_selection() {
    let mut desktop = Desktop::new();
    desktop.select_pair();
    desktop.right_click("Synthetic Alpha");
    desktop.click("标记为在读", false);
    assert_eq!(desktop.reading(), ["alpha", "beta"]);
    desktop.app.state.dispatch(UiAction::Undo);
    assert!(desktop.reading().is_empty());
    desktop.app.state.dispatch(UiAction::Redo);
    assert_eq!(desktop.reading(), ["alpha", "beta"]);
}

/// 右击选区外的行只更新右击的文献。
#[test]
fn right_click_unchecked_row_updates_only_that_row() {
    let mut desktop = Desktop::new();
    desktop.select_pair();
    desktop.right_click("Synthetic Gamma");
    desktop.click("标记为在读", false);
    assert_eq!(desktop.reading(), ["gamma"]);
}

/// 右键菜单保留打开时的范围。
#[test]
fn open_context_menu_survives_selection_changes() {
    let mut desktop = Desktop::new();
    desktop.select_pair();
    desktop.right_click("Synthetic Alpha");
    desktop.app.state.dispatch(UiAction::Governance(GovAction::ClearChecked));
    desktop.frame();
    desktop.click("标记为在读", false);
    assert_eq!(desktop.reading(), ["alpha", "beta"]);
}

/// 删除取消保留文献，确认只删除冻结的范围。
#[test]
fn paper_delete_confirmation_is_frozen_and_cancel_is_read_only() {
    let mut desktop = Desktop::new();
    desktop.select_pair();
    desktop.right_click("Synthetic Alpha");
    desktop.click("移入回收站", false);
    desktop.click("取消", false);
    assert!(desktop.papers().iter().all(|paper| paper.deleted_at.is_none()));
    desktop.right_click("Synthetic Alpha");
    desktop.click("移入回收站", false);
    desktop.app.state.dispatch(UiAction::Governance(GovAction::ClearChecked));
    desktop.app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(PaperId::new("gamma").unwrap())));
    desktop.click("删除", false);
    let removed: Vec<_> = desktop.papers().into_iter().filter(|paper| paper.deleted_at.is_some())
        .map(|paper| paper.id.to_string()).collect();
    assert_eq!(removed, ["alpha", "beta"]);
    assert_eq!(desktop.app.state.view.gov.checked_ids.iter().map(ToString::to_string).collect::<Vec<_>>(), ["gamma"]);
}

/// 右键加标签打开冻结表单，取消保持数据库。
#[test]
fn right_click_add_tags_cancel_keeps_the_library() {
    let mut desktop = Desktop::new();
    desktop.select_pair();
    desktop.right_click("Synthetic Alpha");
    desktop.click("添加标签…", false);
    assert_eq!(desktop.app.state.view.gov.bulk_edit_ids.len(), 2);
    desktop.click("取消", false);
    assert!(desktop.papers().iter().all(|paper| paper.tags.is_empty()));
    assert_eq!(desktop.app.state.view.gov.checked_ids.len(), 2);
}

/// 未点击确认时全库重查不会启动联网作业。
#[test]
fn force_all_enrichment_preview_can_be_cancelled() {
    let mut desktop = Desktop::new();
    desktop.app.state.dispatch(UiAction::Governance(GovAction::ReviewPaperChange {
        ids: Vec::new(), change: PaperBatchChange::ForceAllEnrich,
    }));
    desktop.render();
    let review = desktop.app.state.view.gov.paper_batch_review.as_ref().unwrap();
    assert_eq!(review.ids.len(), 3);
    assert!(review.summary.contains("全库 3 篇待补文献"));
    assert!(!desktop.app.state.view.integrations.enrich.running);
    desktop.click("取消", false);
    assert!(desktop.app.state.view.gov.paper_batch_review.is_none());
    assert!(!desktop.app.state.view.integrations.enrich.running);
}

/// 展开的非选中行区分云端和缺失，并确认移除。
#[test]
fn attachment_subrow_distinguishes_availability_and_manages_links() {
    let mut desktop = Desktop::new();
    desktop.seed_attachments();
    desktop.click("Synthetic Alpha", false);
    desktop.click("展开/收起附件列表", false);
    desktop.point("本地");
    desktop.point("缺文件");
    desktop.point("云端");
    desktop.right_click("Missing fixture.csv");
    desktop.click("移除附件（保留磁盘文件）", false);
    desktop.click("取消", false);
    assert_eq!(desktop.papers()[2].attachments.len(), 3);
    desktop.right_click("Missing fixture.csv");
    desktop.click("移除附件（保留磁盘文件）", false);
    desktop.click("移除", false);
    assert_eq!(desktop.papers()[2].attachments.len(), 2);
    assert!(desktop.dir.path().join("local.csv").is_file());
}
