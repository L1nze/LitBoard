//! 从文献发现收藏到隔离主库并重开核对题录。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_research::{ExtId, ResearchWork};
use litboard_ui::{UiAction, research_view::Action};

/// 合成三篇同名论文，编号、学位和 DOI 各自独立。
fn work(index: usize, doi: &str) -> ResearchWork {
    ResearchWork {
        id: format!("local:thesis-{index}"),
        title: "几个不同研究使用同一个论文标题".into(),
        doi: doi.into(),
        work_type: "doctoral-thesis".into(),
        lang: "zh".into(),
        year: Some(2024),
        page_url: "https://example.invalid/theses".into(),
        abstract_text: format!("第 {index} 篇论文摘要"),
        authors: vec![litboard_research::AuthorEntry { name:"来源作者".into(), orcid:None }],
        extra_ids: vec![ExtId { kind: "wanfang".into(), value: format!("thesis_Y1234{index}") }],
        ..Default::default()
    }
}

/// 无 DOI 同名条目不阻挡新收藏，重复点击保持原 ID。
#[test]
fn same_title_distinct_theses_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    let works = [work(1, ""), work(2, "10.1000/second"), work(3, "10.1000/third")];
    app.research_db.as_ref().unwrap().with_db_mut(|d| d.upsert_works(&works)).unwrap();
    app.view.integrations.discovery.rows = works.iter().map(|w| (w.clone(), "wanfang".into())).collect();
    for index in [0, 1, 2, 1] { app.dispatch(UiAction::Discovery(Action::ImportToLibrary(index))); }
    drop(app);
    let saved = WorkspaceService::open(root, root).unwrap();
    assert_eq!(saved.workspace().papers.len(), 3);
    for w in &works { verify_work(&saved, w); }
}

/// 核对来源编号、原始身份及每篇论文自己的元数据。
fn verify_work(saved: &WorkspaceService, w: &ResearchWork) {
    let p = saved.workspace().papers.iter().find(|p| p.research_ids.contains(&w.id)).unwrap();
    assert_eq!(p.doi, w.doi);
    assert_eq!(p.entry_type, "phdthesis");
    assert_eq!(p.original_type, "doctoral-thesis");
    assert_eq!(p.language, "zh");
    assert_eq!(p.url, w.page_url);
    assert_eq!(p.abstract_text, w.abstract_text);
    assert_eq!(p.source_meta["wanfangId"], w.extra_ids[0].value);
}

/// 规范 DOI 合并且不覆盖手工修改过的书目字段。
#[test]
fn normalized_doi_preserves_manual_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut seeded = WorkspaceService::open(root, root).unwrap();
    seeded.replace_all(serde_json::from_value(serde_json::json!({"papers":[{
        "id":"manual","doi":"https://doi.org/10.1000/SECOND","title":"Edited title","entryType":"book",
        "abstract":"Manual abstract","url":"https://example.invalid/manually-set","authors":["Manual author"],
        "sourceMeta":{"testFlag":"unchanged"}
    }]})).unwrap()).unwrap();
    drop(seeded);
    let mut app = AppState::open_library(root, root).unwrap();
    let row = work(2, "10.1000/second");
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(std::slice::from_ref(&row))).unwrap();
    app.view.integrations.discovery.rows = vec![(row.clone(),"wanfang".into())];
    app.dispatch(UiAction::Discovery(Action::ImportToLibrary(0)));
    drop(app);
    let saved = WorkspaceService::open(root, root).unwrap();
    assert_eq!(saved.workspace().papers.len(), 1);
    let paper = &saved.workspace().papers[0];
    assert_eq!((paper.id.as_str(),paper.title.as_str(),paper.entry_type.as_str()),("manual","Edited title","book"));
    assert_eq!(paper.abstract_text,"Manual abstract");
    assert_eq!(paper.url,"https://example.invalid/manually-set");
    assert_eq!(paper.authors,["author, Manual"]);
    assert_eq!(paper.source_meta["testFlag"],"unchanged");
    assert_eq!(paper.source_meta["wanfangId"],row.extra_ids[0].value);
    assert!(paper.research_ids.contains(&row.id));
}

/// 同一来源编号的不同 DOI 必须明确拒绝合并。
#[test]
fn native_identity_doi_conflict_returns_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut seeded = WorkspaceService::open(root, root).unwrap();
    seeded.replace_all(serde_json::from_value(serde_json::json!({"papers":[{
        "id":"manual","doi":"10.1000/first","title":"Edited title",
        "sourceMeta":{"wanfangId":"thesis_Y12342"}
    }]})).unwrap()).unwrap();
    drop(seeded);
    let mut app = AppState::open_library(root, root).unwrap();
    let row = work(2,"10.1000/second");
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(std::slice::from_ref(&row))).unwrap();
    app.view.integrations.discovery.rows = vec![(row,"wanfang".into())];
    let result = app.dispatch(UiAction::Discovery(Action::ImportToLibrary(0)));
    assert!(result.toast.unwrap().contains("DOI 冲突"));
    drop(app);
    let saved = WorkspaceService::open(root,root).unwrap();
    assert_eq!(saved.workspace().papers.len(),1);
    assert_eq!(saved.workspace().papers[0].doi,"10.1000/first");
    assert!(saved.workspace().papers[0].research_ids.is_empty());
}

/// 同号的不同来源分别收藏，重开后各自匹配。
#[test]
fn same_number_different_sources_stay_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    let works = ["pmid", "pubscholar"].map(|kind| ResearchWork {
        id: format!("local:{kind}"),
        title: "Same title".into(),
        extra_ids: vec![ExtId { kind: kind.into(), value: "12345678".into() }],
        ..Default::default()
    });
    app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(&works)).unwrap();
    app.view.integrations.discovery.rows = works.iter().map(|w| (w.clone(), w.extra_ids[0].kind.clone())).collect();
    for index in [0, 1, 0, 1] { app.dispatch(UiAction::Discovery(Action::ImportToLibrary(index))); }
    drop(app);
    let saved = WorkspaceService::open(root, root).unwrap();
    assert_eq!(saved.workspace().papers.len(), 2);
    for work in works {
        let paper = saved.workspace().papers.iter().find(|p| p.research_ids.contains(&work.id)).unwrap();
        assert_eq!(paper.research_ids, [work.id, format!("{}:12345678", work.extra_ids[0].kind)]);
    }
}
