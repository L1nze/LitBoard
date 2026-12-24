//! 用窗口拖放事件验证文献建条和 AI 附件的分流及落盘。
#![forbid(unsafe_code)]

use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{RightPanelTab, UiAction, install_translations, litboard_light_theme};
use std::path::PathBuf;

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    root: tempfile::TempDir,
}

impl Desktop {
    /// 打开隔离库并完成首次布局。
    fn open(ai: bool) -> Self {
        install_translations();
        let root = tempfile::tempdir().unwrap();
        let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
        if ai { app.state.view.right_panel = RightPanelTab::AiAssistant; }
        let mut ctx = Context::new(litboard_light_theme());
        let mut target = Offscreen::new(1280.0, 820.0, 1.0).unwrap();
        for _ in 0..3 { ctx.frame(&mut target, &mut app); }
        Self { app, ctx, target, root }
    }

    /// 生成可读取的测试 PDF。
    fn pdf(&self, name: &str) -> PathBuf {
        let path = self.root.path().join(format!("论文 {name}.PDF"));
        let page = SamplePageSpec::new(595.0, 842.0, &[name, "DropSearchNeedle"]);
        std::fs::write(&path, build_sample_pdf(name, &[page], &[])).unwrap();
        path
    }

    /// 模拟一次来自资源管理器的拖放。
    fn drop_at(&mut self, paths: &[PathBuf], pointer: Option<(f32, f32)>) {
        self.ctx.input.pointer = pointer;
        self.ctx.input.dropped.extend_from_slice(paths);
        self.render();
    }

    /// 等待布局和虚拟列表稳定。
    fn render(&mut self) {
        for _ in 0..3 { self.ctx.frame(&mut self.target, &mut self.app); }
    }

    /// 按单元格文本定位到实际显示的行。
    fn cell(&self, label: &str) -> (f32, f32) {
        let tree = self.ctx.accessibility();
        let rect = tree.nodes.iter().filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
            .filter_map(|(_, n)| n.bounds()).find(|r| r.x0 > 240.0 && r.x0 < 900.0 && r.y0 > 210.0 && r.y1 < 770.0)
            .unwrap_or_else(|| panic!("missing table cell: {label}"));
        (rect.x0 as f32 + 5.0, (rect.y0 + rect.y1) as f32 / 2.0)
    }
}

/// 落到未选中的行也只给目标文献加附件。
#[test]
fn dropping_on_paper_attaches_instead_of_creating() {
    let mut d = Desktop::open(true);
    let articles = [d.pdf("Alpha article"), d.pdf("Beta article")];
    d.drop_at(&articles, Some((500.0, 500.0)));
    let target = d.app.state.view.visible_papers[1].clone();
    let row = d.cell(&target.title);
    let extra = [d.pdf("Supplement"), d.pdf("Appendix")];
    d.drop_at(&extra, Some(row));
    assert_eq!(d.app.state.view.visible_papers.len(), 2);
    let papers = &d.app.state.view.visible_papers;
    let files = &papers.iter().find(|p| p.id == target.id).unwrap().attachments;
    assert_eq!(files.len(), 3);
    assert_eq!(files[0].id, target.attachments[0].id);
    assert_eq!(papers.iter().find(|p| p.id != target.id).unwrap().attachments.len(), 1);
    assert!(d.app.state.view.agent.pending_attachments.is_empty());
    let row = d.cell(&target.title);
    d.drop_at(&extra, Some(row));
    let root = d.root.path();
    drop(d.app);
    let reopened = LitBoardApp::open_library(root, root).unwrap();
    let paper = reopened.state.view.visible_papers.iter().find(|p| p.id == target.id).unwrap();
    assert_eq!(paper.attachments.len(), 3);
}

/// 拖到展开的附件名时归入其所属文献。
#[test]
fn dropping_on_attachment_row_uses_parent() {
    let mut d = Desktop::open(false);
    let initial = d.pdf("Original");
    d.drop_at(&[initial], Some((500.0, 500.0)));
    let view = &mut d.app.state.view;
    let paper = view.visible_papers[0].clone();
    view.expanded_paper_ids.insert(paper.id);
    d.render();
    let child = d.cell(&paper.attachments[0].file_name);
    let extra = d.pdf("Supplement");
    d.drop_at(&[extra], Some(child));
    assert_eq!(d.app.state.view.visible_papers.len(), 1);
    assert_eq!(d.app.state.view.visible_papers[0].attachments.len(), 2);
}

/// 空库接收 PDF 后应建立带附件的可持久化条目。
#[test]
fn library_drop_creates_and_persists_paper() {
    let mut desktop = Desktop::open(false);
    let path = desktop.pdf("Paper from desktop");
    desktop.drop_at(&[path], Some((520.0, 450.0)));
    let rows = &desktop.app.state.view.visible_papers;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Paper from desktop");
    assert!(PathBuf::from(&rows[0].attachments[0].path).is_file());
    drop(desktop.app);
    let root = desktop.root.path();
    let reopened = LitBoardApp::open_library(root, root).unwrap();
    assert_eq!(reopened.state.view.visible_papers.len(), 1);
}

/// 虚拟列表滚动后按当前可见行投递。
#[test]
fn scrolled_table_drop_uses_visible_paper() {
    let mut d = Desktop::open(false);
    let bib = (0..60).map(|i| format!("@article{{item{i},title={{Study {i:02}}},year={{2025}}}}\n"))
        .collect::<String>();
    d.app.state.dispatch(UiAction::SubmitPasteBibtex(bib));
    d.render();
    assert_eq!(d.app.state.view.visible_papers.len(), 60);
    d.app.state.view.selected_row = Some(59);
    d.render();
    let title = d.app.state.view.visible_papers[55].title.clone();
    let location = d.cell(&title);
    let file = d.pdf("Scrolled attachment");
    d.drop_at(&[file], Some(location));
    let papers = &d.app.state.view.visible_papers;
    assert_eq!(papers.len(), 60);
    let attached: Vec<_> = papers.iter().filter(|p| !p.attachments.is_empty()).collect();
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].title, title);
}

/// 拖入当前文件夹后可见，全文索引可查。
#[test]
fn drop_respects_folder_and_indexes_text() {
    let mut desktop = Desktop::open(false);
    let state = &mut desktop.app.state;
    state.dispatch(UiAction::CreateFolder { name: "测试".into(), parent_id: String::new() });
    let folder = state.view.folders[0].id.clone();
    state.dispatch(UiAction::SelectFolder(Some(folder.clone())));
    let path = desktop.pdf("Folder article");
    desktop.drop_at(&[path], Some((500.0, 380.0)));
    let state = &mut desktop.app.state;
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.selected_folder, Some(folder));
    assert_eq!(state.view.folders[0].count, 1);
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("DropSearchNeedle".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
}

/// 弹窗打开时不得向底层文献库或助手投递。
#[test]
fn modal_blocks_file_drops() {
    let mut desktop = Desktop::open(true);
    desktop.app.state.view.settings_open = true;
    let paths = [desktop.pdf("Not an import")];
    desktop.drop_at(&paths, Some((500.0, 400.0)));
    desktop.drop_at(&paths, Some((1100.0, 710.0)));
    assert!(desktop.app.state.view.agent.pending_attachments.is_empty());
    assert!(desktop.app.state.view.visible_papers.is_empty());
}

/// 只导入 PDF，避免误将其他文件当作整库备份。
#[test]
fn mixed_drop_ignores_json_and_directories() {
    let mut desktop = Desktop::open(false);
    let snapshot = desktop.root.path().join("library.json");
    std::fs::write(&snapshot, r#"{"papers":[{"id":"wrong","title":"unexpected"}]}"#).unwrap();
    let folder = desktop.root.path().join("folder.pdf");
    std::fs::create_dir(&folder).unwrap();
    let pdf = desktop.pdf("Only PDF");
    desktop.drop_at(&[pdf, snapshot, folder], None);
    let rows = &desktop.app.state.view.visible_papers;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Only PDF");
}

/// 旧版支持的其他文档同样进入受管目录。
#[test]
fn loose_documents_follow_the_folder_whitelist() {
    let mut d = Desktop::open(false);
    let original = d.root.path().join("research.docx");
    std::fs::write(&original, b"synthetic docx").unwrap();
    let paper = d.pdf("Mixed documents");
    d.drop_at(&[original.clone(), paper], Some((510.0, 560.0)));
    let rows = &d.app.state.view.visible_papers;
    assert_eq!(rows.len(), 2);
    let doc = rows.iter().flat_map(|p| &p.attachments).find(|a| a.file_name == "research.docx").unwrap();
    assert_eq!(doc.kind, "other");
    assert_ne!(PathBuf::from(&doc.path), original);
    assert_eq!(std::fs::read(&doc.path).unwrap(), b"synthetic docx");
}

/// AI 面板展开时，表格上的拖放仍应建条。
#[test]
fn assistant_does_not_intercept_library_drops() {
    let mut desktop = Desktop::open(true);
    let paths = [desktop.pdf("First article"), desktop.pdf("Second article")];
    desktop.drop_at(&paths, Some((520.0, 450.0)));
    assert!(desktop.app.state.view.agent.pending_attachments.is_empty());
    assert_eq!(desktop.app.state.view.visible_papers.len(), 2);
    desktop.drop_at(&paths, Some((520.0, 450.0)));
    assert_eq!(desktop.app.state.view.visible_papers.len(), 2);
}

/// 拖到 AI 输入框仅创建待发送附件。
#[test]
fn composer_drop_attaches_without_importing() {
    let mut desktop = Desktop::open(true);
    let tree = desktop.ctx.accessibility();
    let rect = tree.nodes.iter().find(|(_, n)| n.role() == cpui::accesskit::Role::MultilineTextInput)
        .unwrap().1.bounds().unwrap();
    let path = desktop.pdf("Reference only");
    desktop.drop_at(&[path], Some((rect.x0 as f32 + 5.0, rect.y0 as f32 + 5.0)));
    assert_eq!(desktop.app.state.view.agent.pending_attachments.len(), 1);
    assert!(desktop.app.state.view.visible_papers.is_empty());
}

/// 行内可接收普通补充材料，空白处不创建此类条目。
#[test]
fn supplementary_table_only_attaches_on_a_row() {
    let mut d = Desktop::open(false);
    let csv = d.root.path().join("supplement.csv");
    std::fs::write(&csv, "name,value\nexample,1").unwrap();
    d.drop_at(&[csv.clone(), d.pdf("Paper for table")], Some((510.0, 560.0)));
    assert_eq!(d.app.state.view.visible_papers.len(), 1);
    let row = d.cell("Paper for table");
    d.drop_at(&[csv], Some(row));
    let files = &d.app.state.view.visible_papers[0].attachments;
    assert_eq!(files.len(), 2);
    assert_eq!(files[1].file_name, "supplement.csv");
}

/// 侧栏全部文献的落点显式指向根。
#[test]
fn all_papers_drop_ignores_the_selected_folder() {
    let mut d = Desktop::open(false);
    d.app.state.dispatch(UiAction::CreateFolder { name: "Current".into(), parent_id: String::new() });
    let folder = d.app.state.view.folders[0].id.clone();
    d.app.state.dispatch(UiAction::SelectFolder(Some(folder.clone())));
    d.render();
    let tree = d.ctx.accessibility();
    let rect = tree.nodes.iter().map(|(_, node)| node)
        .find(|n| n.label() == Some("全部文献") || n.value() == Some("全部文献")).unwrap().bounds().unwrap();
    let point = (rect.x0 as f32 + 4.0, (rect.y0 + rect.y1) as f32 / 2.0);
    d.drop_at(&[d.pdf("At library root")], Some(point));
    assert_eq!(d.app.state.view.selected_folder, Some(folder));
    assert!(d.app.state.view.visible_papers.is_empty());
    d.app.state.dispatch(UiAction::SelectFolder(None));
    assert_eq!(d.app.state.view.visible_papers.len(), 1);
}

/// 侧栏和助手同时打开时，保留可点击排序的标题宽度。
#[test]
fn title_is_legible_beside_the_assistant() {
    let mut d=Desktop::open(true);
    let articles=[d.pdf("A paper with a long title"),d.pdf("Another paper with details")];
    d.drop_at(&articles, Some((500.,500.)));
    let tree=d.ctx.accessibility();
    let rect=tree.nodes.iter().filter(|(_,n)|n.label()==Some("标题"))
        .filter_map(|(_,n)|n.bounds()).find(|r|r.x0>240. && r.x0<900.).expect("title header");
    assert!(rect.x1-rect.x0>=150., "narrow title: {rect:?}");
    d.ctx.input.pointer=Some((((rect.x0+rect.x1)*0.5) as f32,((rect.y0+rect.y1)*0.5) as f32));
    let prev=d.app.state.view.table_sort;
    d.ctx.input.pressed=true;
    d.ctx.input.down=true;
    d.ctx.frame(&mut d.target,&mut d.app);
    d.ctx.input.released=true;
    d.ctx.input.down=false;
    d.render();
    assert_ne!(d.app.state.view.table_sort,prev);
    d.ctx.input.pointer=Some((520.,290.));
    for _ in 0..4 {
        d.ctx.input.scroll_x = 600.;
        d.ctx.frame(&mut d.target,&mut d.app);
    }
    d.ctx.input.scroll_x = 0.;
    d.render();
    let tree=d.ctx.accessibility();
    assert!(tree.nodes.iter().filter(|(_,n)|n.label()==Some("评分"))
        .filter_map(|(_,n)|n.bounds()).any(|r|r.x0>240. && r.x1<=930. && r.y0<250.));
}
