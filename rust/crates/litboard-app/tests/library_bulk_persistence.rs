//! 文献批量治理的离线 SQLite 持久化与冲突回归。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_types::PaperId;
use litboard_ui::{BulkField, GovAction, PaperBatchChange, UiAction};
use serde_json::json;
use tempfile::TempDir;

struct LibraryFixture(TempDir);

impl LibraryFixture {
    /// 初始化带作者、编辑者、日期、目录和标签的临时库。
    fn new() -> Self {
        let fixture = Self(tempfile::tempdir().unwrap());
        fixture.service().replace_all(serde_json::from_value(json!({
            "folders":[{"id":"root","name":"Collections"}],
            "papers":[
                {"id":"a","title":"Alpha","tags":["old", "keep"],"date":"2024-05-14",
                 "language":"zh","abstract":"Initial abstract","doi":"10.1000/a","notes":"Saved note A",
                 "creators":[{"name":"Author A","family":"","given":"","creatorType":"author"},
                             {"name":"Editor A","family":"","given":"","creatorType":"editor"}]},
                {"id":"b","title":"Beta","tags":["original"],"year":2025,"language":"en","doi":"10.1000/b"},
                {"id":"c","title":"Control","tags":["keep"]}
            ]
        })).unwrap()).unwrap();
        fixture
    }

    /// 使用独立数据库连接访问夹具。
    fn service(&self) -> WorkspaceService {
        WorkspaceService::open(self.0.path(), self.0.path()).unwrap()
    }

    /// 启动隔离应用状态。
    fn app(&self) -> AppState {
        AppState::open_library(self.0.path(), self.0.path()).unwrap()
    }

    /// 重开临时库验证已保存的数据。
    fn snapshot(&self) -> WorkspaceSnapshot {
        self.service().workspace().clone()
    }
}

/// 将测试 ID 转为正式库标识。
fn ids(raw: &[&str]) -> Vec<PaperId> {
    raw.iter().map(|id| PaperId::new(*id).unwrap()).collect()
}

/// 批量字段清空、更新和标签替换可一起撤销。
#[test]
fn bulk_field_preview_matches_the_frozen_commit_and_one_undo() {
    let fixture = LibraryFixture::new();
    let before = fixture.snapshot();
    let mut app = fixture.app();
    let change = edit_fields();
    app.dispatch(UiAction::Governance(GovAction::ReviewPaperChange { ids: ids(&["a", "b"]), change }));
    let review = app.view.gov.paper_batch_review.take().unwrap();
    assert!(review.can_apply && review.summary.contains("2 / 2"));
    assert!(review.distribution.iter().any(|value| value.contains("Initial abstract ×1")));
    assert_eq!(fixture.snapshot(), before);
    app.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(ids(&["c"]).remove(0))));
    app.dispatch(UiAction::Governance(GovAction::ApplyPaperChange { ids: review.ids, change: review.change }));
    let after = fixture.snapshot();
    assert_eq!(after.papers[2], before.papers[2]);
    for paper in &after.papers[..2] { assert_bulk_changes(paper); }
    assert!(after.papers[0].creators.iter().any(|creator| creator.creator_type == "editor"));
    assert_eq!(after.notes, before.notes);
    app.dispatch(UiAction::Undo);
    assert_eq!(fixture.snapshot(), before);
    app.dispatch(UiAction::Redo);
    assert_eq!(fixture.snapshot(), after);
    let second_fixture = LibraryFixture::new();
    let other = second_fixture.app();
    assert!(other.view.gov.paper_batch_review.is_none());
    assert!(!fixture.app().view.can_undo);
}

/// 构造混合设置、清空、整组标签替换的操作。
fn edit_fields() -> PaperBatchChange {
    PaperBatchChange::Edit([
        (BulkField::Title, "Shared title".into()),
        (BulkField::Authors, "Ng, Alex；Tan, Bo".into()),
        (BulkField::Doi, String::new()),
        (BulkField::Year, String::new()),
        (BulkField::Abstract, String::new()),
        (BulkField::Language, "fr".into()),
        (BulkField::Tags, "one, two, one".into()),
        (BulkField::Venue, "New journal".into()),
    ].into())
}

/// 检查所有参与批量编辑的字段。
fn assert_bulk_changes(paper: &PaperSnapshot) {
    assert_eq!(&paper.title, "Shared title");
    assert_eq!(&paper.venue, "New journal");
    assert_eq!(&paper.language, "fr");
    assert!(paper.doi.is_empty() && paper.date.is_empty() && paper.abstract_text.is_empty());
    assert_eq!(paper.year, None);
    assert_eq!(paper.authors, ["Ng, Alex", "Tan, Bo"]);
    assert_eq!(paper.tags, ["one", "two"]);
}

/// 部分冲突提交其余文献且一次撤销尊重远端。
#[test]
fn bulk_field_partial_conflict_preserves_the_concurrent_version() {
    let fixture = LibraryFixture::new();
    let mut app = fixture.app();
    let mut remote = fixture.service();
    let mut changed = remote.workspace().papers[0].clone();
    changed.title = "Concurrent title".into();
    remote.upsert_paper(changed);
    remote.save_incremental().unwrap().into_result().unwrap();
    let fx = app.dispatch(UiAction::Governance(GovAction::ApplyPaperChange {
        ids: ids(&["a", "b"]), change: edit_fields(),
    }));
    assert!(fx.toast.unwrap().contains("冲突"));
    assert_eq!(fixture.snapshot().papers[0].title, "Concurrent title");
    assert_bulk_changes(&fixture.snapshot().papers[1]);
    app.dispatch(UiAction::Undo);
    let reopened = fixture.snapshot();
    assert_eq!(reopened.papers[0].title, "Concurrent title");
    assert_eq!(reopened.papers[1].title, "Beta");
}

/// 新建并归入动作的合成输入。
fn create_folder() -> UiAction {
    UiAction::Governance(GovAction::CreatePaperFolder {
        paper_id: ids(&["a"]).remove(0), parent_id: "root".into(), name: "Child".into(),
    })
}

/// 双连接冲突不遗留空目录，恢复基线后可重试。
#[test]
fn folder_assignment_is_atomic_retryable_and_one_history_step() {
    let fixture = LibraryFixture::new();
    let initial = fixture.snapshot();
    let mut app = fixture.app();
    let mut remote = fixture.service();
    let mut concurrent = remote.workspace().papers[0].clone();
    concurrent.title = "Concurrent title".into();
    remote.upsert_paper(concurrent);
    remote.save_incremental().unwrap().into_result().unwrap();
    let failure = app.dispatch(create_folder());
    assert!(failure.toast.unwrap().contains("冲突"));
    assert_eq!(fixture.snapshot().folders, initial.folders);
    assert!(!app.view.can_undo && !app.has_unsaved_library_changes());
    assert!(remote.undo());
    remote.save_incremental().unwrap().into_result().unwrap();
    let retry = app.dispatch(create_folder());
    assert!(retry.toast.unwrap().contains("已创建"));
    let assigned = fixture.snapshot();
    assert_eq!(assigned.folders.len(), 2);
    assert_eq!(assigned.folders[1].parent_id, "root");
    assert_eq!(assigned.papers[0].folder_ids, [assigned.folders[1].id.clone()]);
    app.dispatch(UiAction::Undo);
    assert_eq!(fixture.snapshot(), initial);
    app.dispatch(UiAction::Redo);
    assert_eq!(fixture.snapshot(), assigned);
}

/// 新打开的文献才检查本机附件及缺失路径。
#[test]
fn attachment_availability_uses_explicit_paper_probe() {
    let fixture = LibraryFixture::new();
    let mut svc = fixture.service();
    let mut paper = svc.workspace().papers[1].clone();
    let local = fixture.0.path().join("synthetic.csv");
    std::fs::write(&local, "test").unwrap();
    paper.attachments = serde_json::from_value(json!([
        {"id":"local","kind":"supp","path":local},
        {"id":"missing","kind":"supp","path":fixture.0.path().join("absent.csv"),"cloudName":"saved.csv"},
        {"id":"remote","kind":"supp","cloudName":"only-remote.csv"}
    ])).unwrap();
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
    let mut app = fixture.app();
    app.dispatch(UiAction::Governance(GovAction::RefreshPaperAttachments(ids(&["b"]).remove(0))));
    let row = app.view.visible_papers.iter().find(|paper| paper.id.as_str() == "b").unwrap();
    assert!(row.attachments.iter().find(|att| att.id == "local").unwrap().is_local);
    let missing = row.attachments.iter().find(|att| att.id == "missing").unwrap();
    let remote = row.attachments.iter().find(|att| att.id == "remote").unwrap();
    assert!(!missing.is_local && !missing.path.is_empty());
    assert!(!remote.is_local && remote.path.is_empty() && !remote.cloud_name.is_empty());
}

/// 批量模板确认保持目标范围并自动编号重名文件。
#[test]
fn batch_pdf_rename_uses_frozen_sources_and_unique_names() {
    let fixture = LibraryFixture::new();
    let originals = [attach_pdf(&fixture, "a"), attach_pdf(&fixture, "b")];
    let occupied = fixture.0.path().join("named.pdf");
    std::fs::write(&occupied, "keep").unwrap();
    let mut app = fixture.app();
    app.dispatch(UiAction::Governance(GovAction::RequestBulkPdfRename(ids(&["a", "b"]))));
    let sources = std::mem::take(&mut app.view.gov.paper_pdf_rename);
    assert_eq!(sources.len(), 2);
    app.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(ids(&["c"]).remove(0))));
    let effects = app.dispatch(UiAction::Governance(GovAction::ConfirmPaperRename { sources, template: "named".into() }));
    assert!(effects.toast.unwrap().contains("2 篇"));
    assert_eq!(std::fs::read_to_string(occupied).unwrap(), "keep");
    let names = fixture.snapshot().papers.iter().filter(|p| !p.pdf_file_name.is_empty())
        .map(|p| p.pdf_file_name.clone()).collect::<Vec<_>>();
    assert_eq!(names, ["named (2).pdf", "named (3).pdf"]);
    assert!(originals.iter().all(|path| !path.exists()));
    app.dispatch(UiAction::Undo);
    assert!(originals.iter().all(|path| path.exists()));
    app.dispatch(UiAction::Redo);
    assert!(originals.iter().all(|path| !path.exists()));
}

/// 单篇确认打开后，变动的原 PDF 不会改名。
#[test]
fn single_pdf_rename_refuses_modified_source_after_confirmation_opens() {
    let fixture = LibraryFixture::new();
    let source = attach_pdf(&fixture, "a");
    let mut app = fixture.app();
    app.dispatch(UiAction::Governance(GovAction::RequestPaperRename {
        paper_id: ids(&["a"]).remove(0), attachment_id: "pdf_a".into(),
    }));
    let sources = std::mem::take(&mut app.view.gov.paper_pdf_rename);
    assert_eq!(sources.len(), 1);
    std::fs::write(&source, "edited after the dialog opened").unwrap();
    let effects = app.dispatch(UiAction::Governance(GovAction::ConfirmPaperRename { sources, template: "named".into() }));
    assert!(effects.toast.unwrap().contains("内容已变化"));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "edited after the dialog opened");
    assert!(!fixture.0.path().join("named.pdf").exists());
    assert_eq!(fixture.snapshot().papers[0].pdf_path, source.to_string_lossy());
}

/// 将合成 PDF 作为指定文献的主附件保存。
fn attach_pdf(fixture: &LibraryFixture, id: &str) -> std::path::PathBuf {
    let source = fixture.0.path().join(format!("{id}.pdf"));
    std::fs::write(&source, format!("%PDF-1.5 {id}")).unwrap();
    let mut svc = fixture.service();
    let mut paper = svc.workspace().papers.iter().find(|paper| paper.id.as_str() == id).unwrap().clone();
    paper.attachments = serde_json::from_value(json!([
        {"id":format!("pdf_{id}"), "kind":"pdf", "path":source, "fileName":format!("{id}.pdf")}
    ])).unwrap();
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
    source
}

#[derive(Default)]
struct OfflineEnrich(std::sync::atomic::AtomicUsize);

impl litboard_app::live_enrich::EnrichHttpClient for OfflineEnrich {
    /// 记录查询并返回离线未命中。
    fn get_text(&self, _: &str, _: &[(&str, &str)]) -> Result<(u16, String), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok((404, String::new()))
    }

    /// 此夹具拒绝上传。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16, String), String> {
        panic!("unexpected upload")
    }
}

/// 确认后仅补所选文献，显式重查绕过近期限制。
#[test]
fn confirmed_enrichment_uses_frozen_scope_and_explicit_force() {
    use std::sync::{Arc, atomic::Ordering};
    let fixture = LibraryFixture::new();
    let mut app = fixture.app();
    let client = Arc::new(OfflineEnrich::default());
    app.set_enrich_client(client.clone());
    for force in [false, true] {
        app.dispatch(UiAction::Governance(GovAction::ReviewPaperChange {
            ids: ids(&["b"]), change: PaperBatchChange::Enrich { force },
        }));
        let review = app.view.gov.paper_batch_review.take().unwrap();
        app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
        let before = client.0.load(Ordering::SeqCst);
        app.dispatch(UiAction::Governance(GovAction::ApplyPaperChange { ids: review.ids, change: review.change }));
        assert_eq!(app.view.integrations.enrich.total, 1);
        finish_enrichment(&mut app);
        assert!(client.0.load(Ordering::SeqCst) > before);
    }
}

/// 等待离线补全完成并提交尝试台账。
fn finish_enrichment(app: &mut AppState) {
    let started = std::time::Instant::now();
    while app.view.integrations.enrich.running {
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        app.poll_background_integrations();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
