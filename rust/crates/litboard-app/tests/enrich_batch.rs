//! 模拟期刊分区服务，核对同刊合并请求、暂停继续及缓存持久化。

use litboard_app::{AppState, live_enrich::{EnrichCredentials, EnrichHttpClient}};
use litboard_integrations::JournalRankProvider;
use litboard_ui::{IntegrationAction, UiAction};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Journals(AtomicUsize);

impl EnrichHttpClient for Journals {
    /// 只接受分区请求。
    fn get_text(&self, url: &str, _: &[(&str, &str)]) -> Result<(u16, String), String> {
        assert!(url.contains("easyscholar.cc"));
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok((200, r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciif":"12.1"}}}}"#.into()))
    }

    /// 此测试无需上传。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16, String), String> {
        panic!("unexpected upload")
    }
}

/// 在临时库中绑定模拟服务。
fn open(path: &std::path::Path, remote: Arc<Journals>) -> AppState {
    let mut app = AppState::open_library(path, path).unwrap();
    app.set_enrich_client(remote);
    app.set_enrich_credentials(EnrichCredentials {
        journal_provider: JournalRankProvider::EasyScholar, journal_api_key: "mock".into(), ..Default::default()
    });
    app
}

/// 驱动 UI 轮询直到任务完成。
fn finish(app: &mut AppState) {
    let end = Instant::now() + Duration::from_secs(5);
    while app.view.integrations.enrich.running {
        assert!(Instant::now() < end);
        app.poll_background_integrations();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 同期刊只发一次请求，中断和缓存均不产生重复查询。
#[test]
fn rank_lookup_reuses_matching_venues_and_skips_fresh_cache() {
    use IntegrationAction::{RefreshVisibleRanks, ToggleEnrichPause};
    let root = tempfile::tempdir().unwrap();
    let remote = Arc::new(Journals::default());
    let mut app = open(root.path(), remote.clone());
    for (i, journal) in ["Nature", "NATURE", "Science"].iter().enumerate() {
        app.dispatch(UiAction::SubmitPasteBibtex(format!("@article{{p{i},title={{Paper {i}}},journal={{{journal}}}}}")));
    }
    app.dispatch(UiAction::Integration(RefreshVisibleRanks));
    app.dispatch(UiAction::Integration(ToggleEnrichPause));
    assert!(app.view.integrations.enrich.paused);
    std::thread::sleep(Duration::from_millis(150));
    assert!(remote.0.load(Ordering::SeqCst) <= 1);
    app.dispatch(UiAction::Integration(ToggleEnrichPause));
    finish(&mut app);
    assert_eq!(remote.0.load(Ordering::SeqCst), 2);
    assert_eq!(app.view.integrations.enrich.updated, 3);
    drop(app);
    let mut app = open(root.path(), remote.clone());
    assert!(app.view.visible_papers.iter().all(|p| p.journal_rank.contains("Q1")));
    app.dispatch(UiAction::Integration(RefreshVisibleRanks));
    assert!(!app.view.integrations.enrich.running);
    app.dispatch(UiAction::SubmitPasteBibtex("@article{p4,title={Later},journal={Nature}}".into()));
    app.dispatch(UiAction::Integration(RefreshVisibleRanks));
    finish(&mut app);
    assert_eq!(app.view.integrations.enrich.updated, 1);
    assert_eq!(remote.0.load(Ordering::SeqCst), 2);
}
