//! Electron 文献编辑、集合删除和批量保存回归（隔离 SQLite）。

use cpui::{Context, Key, Offscreen};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_types::PaperId;
use litboard_ui::{AddPaperDraft, GovAction, ResultViewMode, UiAction};
use std::path::Path;

/// 以指定工作区快照初始化隔离文献库。
fn seed(dir: &Path, value: serde_json::Value) {
    let mut svc = WorkspaceService::open(dir, dir).unwrap();
    let ws: WorkspaceSnapshot = serde_json::from_value(value).unwrap();
    svc.replace_all(ws).unwrap();
}

/// 重新连接隔离库并读取单篇文献快照。
fn single_paper(dir: &Path) -> PaperSnapshot {
    WorkspaceService::open(dir, dir).unwrap().workspace().papers[0].clone()
}

/// 验证编辑保留结构化作者及日期，期刊变化清除旧评级。
#[test]
fn edit_preserves_structured_creators_and_date_and_clears_stale_rank() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"papers":[{
            "id":"paper","title":"Original", "date":"2024-03-15", "venue":"Old Journal",
            "creators":[{"creatorType":"author","family":"Smith","given":"Alice","name":""},
                {"creatorType":"author","family":"Lin","given":"Wei","name":""},
                {"creatorType":"editor","family":"Doe","given":"Eve","name":""}],
            "journalRank":{"jcr":"Q1"},"journalRankCheckedAt":100
        }]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectPaper(Some(PaperId::new("paper").unwrap())));
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.title = "Edited".into();
    app.dispatch(UiAction::SavePaperEdits(draft));
    let p = single_paper(dir.path());
    assert_eq!(p.authors, ["Smith, Alice", "Lin, Wei"]);
    assert_eq!(p.creators.len(), 3);
    assert_eq!(p.date, "2024-03-15");
    assert!(p.journal_rank.is_some());
    app.view.begin_inline_edit();
    let mut draft = app.view.edit_draft.clone();
    draft.authors = "Other, Jane; Lin, Wei".into();
    draft.venue = "New Journal".into();
    app.dispatch(UiAction::SavePaperEdits(draft));
    assert_changed_author_and_venue(&single_paper(dir.path()));
}

/// 核对作者期刊修改后编辑者与日期保留、旧评级清除。
fn assert_changed_author_and_venue(p: &PaperSnapshot) {
    assert_eq!(p.authors, ["Other, Jane", "Lin, Wei"]);
    assert!(
        p.creators
            .iter()
            .any(|c| c.creator_type == "editor" && c.family == "Doe")
    );
    assert_eq!(p.date, "2024-03-15");
    assert!(p.journal_rank.is_none());
    assert!(p.journal_rank_checked_at.is_none());
}

/// 验证手动添加按分号拆分作者及按规范化DOI去重。
#[test]
fn manual_add_uses_semicolon_authors_and_normalized_doi_identity() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::open_library(dir.path(), dir.path()).unwrap();
    let draft = AddPaperDraft {
        title: "Manual title".into(),
        authors: "Smith, Alice; Lin, Wei".into(),
        doi: "10.1234/manual".into(),
        ..Default::default()
    };
    state.dispatch(UiAction::SubmitAddPaper(draft));
    let p = single_paper(dir.path());
    assert_eq!(p.authors, ["Smith, Alice", "Lin, Wei"]);
    state.dispatch(UiAction::SubmitAddPaper(AddPaperDraft {
        title: "Other title".into(),
        authors: "Other, Bob".into(),
        doi: "https://doi.org/10.1234/MANUAL".into(),
        ..Default::default()
    }));
    assert_eq!(state.view.stats.total_active, 1);
    assert_eq!(single_paper(dir.path()).authors, p.authors);
}

/// 验证删除文件夹标记全部后代并保留成员文献。
#[test]
fn deleting_a_folder_tombstones_all_descendants_and_preserves_members() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"folders":[
        {"id":"A","name":"A"},{"id":"B","name":"B","parentId":"A"},
        {"id":"C","name":"C","parentId":"B"},{"id":"D","name":"D"}
    ],"papers":[{"id":"p1","title":"Member","folderIds":["A","B","C","D"],
       "attachments":[{"id":"att1","kind":"pdf","path":"/synthetic.pdf"}],"notes":"Keep note"}]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectFolder(Some("C".into())));
    app.dispatch(UiAction::DeleteFolder("A".into()));
    assert!(app.view.selected_folder.is_none());
    assert_eq!(
        app.view
            .folders
            .iter()
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>(),
        ["D"]
    );
    assert_deleted_subtree_persisted(dir.path());
}

/// 重开核对子树删除标记及文献其他归属、附件和笔记。
fn assert_deleted_subtree_persisted(dir: &Path) {
    let reopened = WorkspaceService::open(dir, dir).unwrap();
    let ws = reopened.workspace();
    assert_eq!(
        ws.folders.iter().filter(|f| f.deleted_at.is_some()).count(),
        3
    );
    assert_eq!(ws.papers[0].folder_ids, ["D"]);
    assert_eq!(ws.papers[0].attachments.len(), 1);
    assert_eq!(ws.notes[0].content, "Keep note");
}

/// 验证批量保存冲突显示实际错误并保留未保存编辑。
#[test]
fn batch_save_conflict_reports_actual_error_and_keeps_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"papers":[{"id":"p1","title":"Original"}]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let mut other = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut p = other.workspace().papers[0].clone();
    p.title = "Other committed title".into();
    other.upsert_paper(p);
    other.save_incremental().unwrap().into_result().unwrap();
    app.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(
        PaperId::new("p1").unwrap(),
    )));
    let fx = app.dispatch(UiAction::Governance(GovAction::BulkAddTag(
        "Local tag".into(),
    )));
    assert!(fx.toast.is_some_and(|s| s.contains("冲突")));
    assert!(app.has_unsaved_library_changes());
    assert_eq!(single_paper(dir.path()).title, "Other committed title");
    assert!(single_paper(dir.path()).tags.is_empty());
}

/// 验证手动查重拒绝仅题名相同项并重定向关联链接。
#[test]
fn manual_dedupe_rejects_title_only_and_redirects_related_links() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"papers":[
            {"id":"a","title":"Same synthetic title","year":2025,"doi":"10.1234/a"},
            {"id":"b","title":"Same synthetic title","year":2025,"doi":"10.1234/a"},
            {"id":"c","title":"Same synthetic title","year":2025,"doi":"10.1234/c","relatedIds":["b"]},
            {"id":"d","title":"Same synthetic title","year":2025}
        ]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::Governance(GovAction::OpenDedupe));
    assert_eq!(app.view.gov.dedupe_groups.len(), 1);
    let keep = PaperId::new("a").unwrap();
    app.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: keep.clone(),
        dup_ids: vec![PaperId::new("c").unwrap()],
    }));
    assert_eq!(app.view.stats.total_active, 4);
    app.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: keep,
        dup_ids: vec![PaperId::new("b").unwrap()],
    }));
    assert_redirect_persisted(dir.path());
}

/// 重开文献库核对第三方关联已指向合并保留项。
fn assert_redirect_persisted(dir: &Path) {
    let reopened = WorkspaceService::open(dir, dir).unwrap();
    assert_eq!(
        reopened
            .workspace()
            .papers
            .iter()
            .find(|p| p.id.as_str() == "c")
            .unwrap()
            .related_ids,
        ["a"]
    );
}

/// 验证添加演示数据保留既有库且拒绝清除活动文献。
#[test]
fn demo_does_not_replace_existing_library_and_purge_rejects_active_paper() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"papers":[{"id":"private_p","title":"Keep synthetic original"}]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::PurgePaper(PaperId::new("private_p").unwrap()));
    assert_eq!(app.view.stats.total_active, 1);
    app.dispatch(UiAction::LoadDemoData);
    let svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert!(svc.workspace().papers.len() > 1);
    assert!(
        svc.workspace()
            .papers
            .iter()
            .any(|p| p.id.as_str() == "private_p" && p.title == "Keep synthetic original")
    );
}

/// 验证默认搜索题名优先且实体搜索保留附件标识。
#[test]
fn default_search_ranks_title_and_entity_search_preserves_attachment_id() {
    let dir = tempfile::tempdir().unwrap();
    seed(
        dir.path(),
        serde_json::json!({"papers":[
            {"id":"a","title":"Other study","abstract":"SOH estimation","addedAt":20},
            {"id":"b","title":"SOH estimation study","authors":["Smith"],"addedAt":10,
            "pdfAnnotations":[{"id":"ann","type":"highlight","color":"#ffd400","text":"hello","attachmentId":"att1","position":{"pageIndex":0},"createdAt":1,"updatedAt":1}]}
        ]}),
    );
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SearchChanged("soh estimation".into()));
    assert_eq!(app.view.visible_papers[0].id.as_str(), "b");
    app.dispatch(UiAction::SetResultView(ResultViewMode::Annotations));
    app.dispatch(UiAction::SearchChanged(
        "author:Smith ann(color:#ffd400)".into(),
    ));
    assert_eq!(app.view.entity_hits.len(), 1);
    assert_eq!(
        app.view.entity_hits[0].attachment_id.as_deref(),
        Some("att1")
    );
}

/// 验证离屏窗口按退出键可取消文献和文件夹删除。
#[test]
fn deleting_papers_and_folders_can_be_canceled_by_escape_in_offscreen() {
    litboard_ui::install_translations();
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).unwrap();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(12);
    ctx.frame(&mut target, &mut app);
    let id = app.state.view.visible_papers[0].id.clone();
    let folder = app.state.view.folders[0].id.clone();
    let total = app.state.view.stats.total_active;
    app.state
        .dispatch(UiAction::Governance(GovAction::RequestDelete {
            paper_id: Some(id),
            permanent: false,
        }));
    assert!(app.state.view.gov.paper_delete.is_some());
    dismiss(&mut ctx, &mut target, &mut app);
    assert_eq!(app.state.view.stats.total_active, total);
    let count = app.state.view.folders.len();
    app.state.dispatch(UiAction::Selection(litboard_ui::SelectionAction::RequestDeleteFolders(vec![folder.clone()])));
    dismiss(&mut ctx, &mut target, &mut app);
    assert_eq!(app.state.view.folders.len(), count);
    app.state.view.gov.folder_rename = Some((folder, "new".into()));
    dismiss(&mut ctx, &mut target, &mut app);
}

/// 模拟退出键并核对治理弹窗关闭。
fn dismiss(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) {
    ctx.frame(target, app);
    ctx.frame(target, app);
    assert!(app.state.view.gov.any_dialog_open());
    ctx.input.push_key(Key::Escape);
    ctx.frame(target, app);
    ctx.frame(target, app);
    assert!(!app.state.view.gov.any_dialog_open());
}
