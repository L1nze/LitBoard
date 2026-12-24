//! 自动登记和全文索引端到端验证。只使用隔离目录及自制文献。
use litboard_app::AppState;
use litboard_library::{PaperChanges, WorkspaceService};
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_research::{ResearchDb, ResearchWork, WorkQuery};
use litboard_search::FulltextStore;
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

/// 驱动桌面实际维护入口直到队列耗尽。
fn settle(app: &mut AppState) {
    let until = Instant::now() + Duration::from_secs(20);
    while let Some(delay) = app.poll_library_maintenance() {
        assert!(Instant::now() < until, "maintenance timeout");
        std::thread::sleep(delay.min(Duration::from_millis(15)));
    }
    assert!(!app.view.settings.research_status.contains("失败"), "{}", app.view.settings.research_status);
    assert!(!app.view.settings.pdf_index_status.contains("失败"), "{}", app.view.settings.pdf_index_status);
}

/// 构造受管附件，不通过导入器预先创建全文索引。
fn seed(root: &Path) {
    let file = root.join("attachments/text.pdf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let pages = [SamplePageSpec::new(595.,842., &["Previously unindexed document"])];
    std::fs::write(&file, build_sample_pdf("Fixture", &pages, &[])).unwrap();
    let mut svc = WorkspaceService::open(root, root).unwrap();
    let data = json!({"papers":[
        {"id":"seed","title":"Study in the local library","attachments":[
            {"id":"file-a","kind":"pdf","path":file,"fileName":"text.pdf","addedAt":17}
        ]},
        {"id":"already","title":"Local edit","doi":"https://doi.org/10.678/abc"},
        {"id":"trash","title":"Trashed title","deletedAt":123}
    ]});
    svc.replace_all(serde_json::from_value(data).unwrap()).unwrap();
    let mut db = ResearchDb::open(root).unwrap();
    db.upsert_works(&[ResearchWork {id:"W1001".into(), doi:"10.678/ABC".into(), title:"Remote original".into(),
        abstract_text:"Protected".into(), ..Default::default()}]).unwrap();
}

/// 延后启动，自动处理历史遗漏，关闭重开后保持幂等。
#[test]
fn startup_registers_only_missing_and_indexes_real_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed(root);
    for turn in 0..2 {
        let mut app = AppState::open_library(root, root).unwrap();
        let db = ResearchDb::open(root).unwrap();
        let index = FulltextStore::open_library(root).unwrap();
        assert!(app.poll_library_maintenance().unwrap() > Duration::from_millis(100));
        assert_eq!(db.stats().unwrap().total, 1 + turn);
        settle(&mut app);
        assert_eq!(db.stats().unwrap().total, 2);
        assert_eq!(db.get_works(&["W1001".into()]).unwrap()[0].title, "Remote original");
        let text = index.get("seed","file-a",false).unwrap().unwrap();
        assert!(text.pages[0].contains("Previously unindexed"));
        assert_eq!(index.stats().unwrap().entries, 1);
        assert!(app.poll_library_maintenance().is_none());
    }
}

/// 运行中导入和重复导入，重开后读取实际调研库。
#[test]
fn bibtex_insert_is_automatic_without_manual_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg,lib) = (dir.path().join("settings"), dir.path().join("library"));
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    settle(&mut app);
    let bib = dir.path().join("papers.bib");
    std::fs::write(&bib, "@article{key, title={New study}, doi={10.1234/XYZ}}").unwrap();
    for _ in 0..2 {
        app.import_local_files(std::slice::from_ref(&bib));
        settle(&mut app);
        let db = ResearchDb::open(&lib).unwrap();
        let got = db.query_works(&WorkQuery {q:"10.1234/xyz".into(),..Default::default()}).unwrap();
        assert_eq!(got.works.len(), 1);
        assert_eq!(got.works[0].title, "New study");
        assert_eq!(db.stats().unwrap().total, 1);
    }
    assert!(!cfg.join("research").exists() && !cfg.join("research.db").exists());
    assert!(!lib.join("research").exists());
}

/// 主动清空优先于首轮自动补建，不影响登记。
#[test]
fn clearing_does_not_immediately_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed(root);
    let mut app = AppState::open_library(root, root).unwrap();
    app.poll_library_maintenance();
    app.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    settle(&mut app);
    assert_eq!(FulltextStore::open_library(root).unwrap().stats().unwrap().entries, 0);
    assert_eq!(ResearchDb::open(root).unwrap().stats().unwrap().total, 2);
}

/// 多窗口冲突只能登记真实提交者，普通编辑只调度索引检查。
#[test]
fn receipt_only_tracks_actual_submissions() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = WorkspaceService::open(dir.path(),dir.path()).unwrap();
    let mut b = WorkspaceService::open(dir.path(),dir.path()).unwrap();
    assert!(matches!(a.take_paper_changes(), PaperChanges::Initial));
    b.take_paper_changes();
    let mut p: PaperSnapshot = serde_json::from_value(json!({"id":"p1","title":"Saved"})).unwrap();
    a.upsert_paper(p.clone());
    assert!(!a.has_paper_changes());
    a.save_incremental().unwrap().into_result().unwrap();
    let PaperChanges::Saved(ids) = a.take_paper_changes() else { panic!("unexpected full scan") };
    assert_eq!(ids.len(), 1);
    assert!(ids["p1"]);
    p.title = "Rejected".into();
    b.upsert_paper(p.clone());
    assert!(b.save_incremental().unwrap().into_result().is_err());
    assert!(!b.has_paper_changes());
    p.title = "Edit".into();
    a.upsert_paper(p);
    a.save_incremental().unwrap().into_result().unwrap();
    let PaperChanges::Saved(ids) = a.take_paper_changes() else { panic!("unexpected full scan") };
    assert_eq!(ids.len(), 1);
    assert!(!ids["p1"]);
}
