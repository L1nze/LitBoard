//! 离线验证发现面板的官网地址、双语提示与人工导入。
use litboard_app::AppState;
use litboard_research::DiscoverySource::Cnki;
use litboard_ui::{UiLanguage, UiAction, research_view::{Action,source_label}};
use std::time::{Duration,Instant};

/// 等待当前发现任务完成。
fn finish(app:&mut AppState) {
    let start = Instant::now();
    while app.view.integrations.discovery.busy {
        assert!(start.elapsed() < Duration::from_secs(10));
        app.poll_background_jobs();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 在隔离调研库中查询知网，验证手工入口及旧查询绑定。
#[test]
fn manual_search_and_import_from_discovery() {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(root.path(),root.path()).unwrap();
    let view = &mut app.view.integrations.discovery;
    view.source = "cnki".into();
    view.query = "城市绿地 & x".into();
    app.dispatch(UiAction::Discovery(Action::Search));
    finish(&mut app);
    let view = &mut app.view.integrations.discovery;
    let status = &view.routes[0];
    assert!(source_label(status,UiLanguage::ZhCn).contains("人工"));
    assert!(source_label(status,UiLanguage::EnUs).contains("Manual search"));
    assert!(status.browser_url.as_ref().unwrap().ends_with("%20%26%20x"));
    view.query = "另一个检索词".into();
    view.page_source = Some(Cnki);
    view.page_text = r#"<table class="result-table-list"><tr><td class="name"><a href="/kcms2/article/abstract?v=list">城市绿地</a></td><td><a data-dbname="CJFQ" data-filename="A42">收藏</a></td></tr></table>"#.into();
    app.dispatch(UiAction::Discovery(Action::ContinueSource(Cnki)));
    finish(&mut app);
    let view = &app.view.integrations.discovery;
    assert_eq!(view.rows[0].0.extra_ids[0].value,"CJFQ.A42");
    assert_eq!(view.routes[0].coverage.pages_scanned,Some(1));
    assert!(view.page_text.is_empty());
    assert_eq!(app.research_db.as_ref().unwrap().with_db(|db| db.stats()).unwrap().total,1);
}
