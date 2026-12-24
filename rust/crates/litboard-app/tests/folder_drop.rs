//! 隔离窗口拖放、目录层级、取消和受管附件持久化回归。
#![forbid(unsafe_code)]

#[path = "folder_drop/fixtures.rs"]
mod fixtures;
#[path = "folder_drop/processing.rs"]
mod processing;
#[path = "folder_drop/attachments.rs"]
mod attachments;
#[path = "folder_drop/empty_workspace.rs"]
mod empty_workspace;

use fixtures::{Desktop, write_epub, write_pdf};
use litboard_app::{AppState, LitBoardApp};
use litboard_ui::UiAction;
use std::path::Path;

/// 重叠根、空枝、重复导入及移动源目录后重开。
#[test]
fn root_drop_imports_supported_documents_once() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("SourceRoot");
    let library = temp.path().join("library");
    prepare_mixed_source(&source);
    let mut desktop = Desktop::open(&library);
    let roots = [source.join("Child"), source.clone(), source.clone()];
    desktop.drop_at(&roots, (520.0, 450.0));
    assert_imported_tree(&desktop.app.state);
    desktop.drop_at(&roots, (520.0, 450.0));
    let state = &desktop.app.state;
    assert_eq!(state.view.folders.len(), 2);
    assert_eq!(state.view.visible_papers.len(), 3);
    assert!(state.view.status_banner.as_deref().unwrap().contains("新增 0 篇、匹配 3 篇"));
    assert!(state.view.visible_papers.iter().all(|p| p.attachments.len() == 1));
    drop(desktop);
    std::fs::rename(&source, temp.path().join("MovedSource")).unwrap();
    assert_reopened_documents(&library);
}

/// 准备含多格式文档和应忽略空枝的目录树。
fn prepare_mixed_source(source: &Path) {
    std::fs::create_dir_all(source.join("Child")).unwrap();
    std::fs::create_dir_all(source.join("Empty")).unwrap();
    write_pdf(&source.join("root.pdf"), "Root paper");
    write_epub(&source.join("Child").join("Book.epub"));
    std::fs::write(source.join("Child").join("Other.docx"), b"synthetic document").unwrap();
    std::fs::write(source.join("Empty").join("ignored.txt"), b"ignore me").unwrap();
}

/// 核对导入后的文件夹层级及文献归属数量。
fn assert_imported_tree(state: &AppState) {
    assert_eq!(state.view.visible_papers.len(), 3, "{:?}", state.view.status_banner);
    assert_eq!(state.view.folders.len(), 2);
    let root = state.view.folders.iter().find(|f| f.name == "SourceRoot").unwrap();
    let child = state.view.folders.iter().find(|f| f.name == "Child").unwrap();
    assert!(root.parent_id.is_empty());
    assert_eq!(child.parent_id, root.id);
    assert_eq!((root.count, child.count), (1, 2));
}

/// 重开文献库核对受管文件存在且全文可检索。
fn assert_reopened_documents(library: &Path) {
    let mut reopened = LitBoardApp::open_library(library, library).unwrap();
    assert_eq!(reopened.state.view.visible_papers.len(), 3);
    for paper in &reopened.state.view.visible_papers {
        let path = Path::new(&paper.attachments[0].path);
        assert!(path.starts_with(library.join("synced-attachments")) && path.is_file(), "{}", path.display());
    }
    reopened.state.dispatch(UiAction::ToggleFulltextSearch);
    for needle in ["FolderSearchNeedle", "FolderEpubNeedle"] {
        reopened.state.dispatch(UiAction::SearchChanged(needle.into()));
        assert_eq!(reopened.state.view.visible_papers.len(), 1, "{needle}");
    }
}

/// 旧目录导入遗留的源路径可通过重导修复为受管副本。
#[test]
fn reimport_repairs_previous_unmanaged_document() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("OldSource");
    let library = temp.path().join("library");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&library).unwrap();
    write_pdf(&source.join("old.pdf"), "Previous folder import");
    let mut old = litboard_library::WorkspaceService::open(&library, &library).unwrap();
    assert_eq!(old.import_folder_tree(&source, 1_700_000_000_000).unwrap().added, 1);
    old.save_incremental().unwrap().into_result().unwrap();
    drop(old);
    let mut desktop = Desktop::open(&library);
    desktop.drop_at(std::slice::from_ref(&source), (520.0, 450.0));
    assert_eq!(desktop.app.state.view.visible_papers.len(), 1);
    drop(desktop);
    std::fs::rename(&source, temp.path().join("MovedOldSource")).unwrap();
    let reopened = LitBoardApp::open_library(&library, &library).unwrap();
    let att = &reopened.state.view.visible_papers[0].attachments[0];
    assert!(Path::new(&att.path).is_file(), "{}", att.path);
    assert!(att.path.contains("synced-attachments"));
}

/// 侧栏命中行优先，空白处沿用当前选中目录。
#[test]
fn sidebar_folder_drop_uses_pointed_target() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("SideSource");
    std::fs::create_dir(&source).unwrap();
    write_pdf(&source.join("paper.pdf"), "Sidebar article");
    let blank = temp.path().join("BlankSource");
    std::fs::create_dir(&blank).unwrap();
    write_pdf(&blank.join("paper.pdf"), "Blank article");
    let mut desktop = Desktop::open(&temp.path().join("library"));
    let selected = desktop.create_folder("SelectedParent");
    let target = desktop.create_folder("SideTarget");
    desktop.app.state.dispatch(UiAction::SelectFolder(Some(selected.clone())));
    desktop.render();
    let point = desktop.folder_point("SideTarget");
    desktop.drop_at(&[source], point);
    assert_eq!(desktop.app.state.view.selected_folder.as_ref(), Some(&selected));
    let imported = desktop.app.state.view.folders.iter().find(|f| f.name == "SideSource").unwrap();
    assert_eq!(imported.parent_id, target);
    desktop.drop_at(&[blank], (520.0, 450.0));
    let imported = desktop.app.state.view.folders.iter().find(|f| f.name == "BlankSource").unwrap();
    assert_eq!(imported.parent_id, selected);
    assert_loose_pdf_uses_sidebar_target(&mut desktop, temp.path(), target);
}

/// 验证散落PDF拖到侧栏时使用命中目录且不改变选中项。
fn assert_loose_pdf_uses_sidebar_target(desktop: &mut Desktop, dir: &Path, target: String) {
    let loose = dir.join("Loose.pdf");
    write_pdf(&loose, "Loose into side");
    let selected = desktop.app.state.view.selected_folder.clone();
    desktop.render();
    let point = desktop.folder_point("SideTarget");
    desktop.drop_at(&[loose], point);
    assert_eq!(desktop.app.state.view.selected_folder, selected);
    desktop.app.state.dispatch(UiAction::SelectFolder(Some(target)));
    assert!(desktop.app.state.view.visible_papers.iter().any(|p| p.title == "Loose into side"));
}

/// 多选目录只改变筛选，外部文件仍按明确落点或主要目录导入。
#[test]
fn multi_folder_selection_preserves_sidebar_and_root_drop_priority() {
    let temp = tempfile::tempdir().unwrap();
    let mut desktop = Desktop::open(&temp.path().join("library"));
    let primary = desktop.create_folder("PrimaryTarget");
    let secondary = desktop.create_folder("SecondaryTarget");
    let pointed = desktop.create_folder("PointedTarget");
    desktop.app.state.dispatch(UiAction::SelectFolder(Some(primary.clone())));
    desktop.app.state.dispatch(UiAction::Selection(litboard_ui::SelectionAction::Folder {
        id: secondary, additive: true, range: false,
    }));
    for (name, label, expected) in [("PointedImport", Some("PointedTarget"), pointed.as_str()),
        ("BlankImport", None, primary.as_str()), ("RootImport", Some("全部文献"), "")] {
        let source = temp.path().join(name);
        std::fs::create_dir(&source).unwrap();
        write_epub(&source.join("book.epub"));
        desktop.render();
        let point = label.map_or((520.,450.), |label| desktop.folder_point(label));
        desktop.drop_at(&[source], point);
        let imported = desktop.app.state.view.folders.iter().find(|f| f.name == name).unwrap();
        assert_eq!(imported.parent_id, expected);
        assert_eq!(desktop.app.state.view.selected_folder.as_deref(), Some(primary.as_str()));
    }
    assert_eq!(desktop.app.state.view.selected_folders.len(),2);
}

/// 助手保留会话 PDF，目录使用当前选中文献夹。
#[test]
fn directory_drop_on_agent_keeps_pdf_separate() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("AgentDropRoot");
    std::fs::create_dir(&source).unwrap();
    write_pdf(&source.join("article.pdf"), "Agent drop article");
    let reference = temp.path().join("reference.pdf");
    write_pdf(&reference, "Reference for chat");
    let mut desktop = Desktop::open(&temp.path().join("library"));
    let parent = desktop.create_folder("Selected");
    desktop.app.state.dispatch(UiAction::SelectFolder(Some(parent.clone())));
    desktop.app.state.view.right_panel = litboard_ui::RightPanelTab::AiAssistant;
    desktop.render();
    let tree = desktop.ctx.accessibility();
    let rect = tree.nodes.iter().find(|(_, node)| node.role() == cpui::accesskit::Role::MultilineTextInput)
        .unwrap().1.bounds().unwrap();
    desktop.drop_at(&[source, reference], (rect.x0 as f32 + 5.0, rect.y0 as f32 + 5.0));
    assert_eq!(desktop.app.state.view.agent.pending_attachments.len(), 1);
    let child = desktop.app.state.view.folders.iter().find(|f| f.name == "AgentDropRoot").unwrap();
    assert_eq!(child.parent_id, parent);
    assert_eq!(desktop.app.state.view.stats.total_active, 1);
}
