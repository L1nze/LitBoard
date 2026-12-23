//! 后台全文索引构建端到端回归：非阻塞调度、进度与取消、指纹增量跳过及多选右键批量构建。

use litboard_app::state::AppState;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{GovAction, SettingsAction, UiAction};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 生成隔离临时测试目录。
fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-ftbg-{tag}-{nanos}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 写入包含指定正文关键词的真实两页 PDF。
fn write_pdf(dir: &std::path::Path, name: &str, token: &str) -> PathBuf {
    let path = dir.join(name);
    let pages = [
        SamplePageSpec::new(400.0, 300.0, &[&format!("Title {token}")]),
        SamplePageSpec::new(400.0, 300.0, &[&format!("Body keyword {token}")]),
    ];
    fs::write(&path, build_sample_pdf(name, &pages, &[])).expect("write pdf");
    path
}

/// 验证全库后台构建、运行期并发/清除保护、进度归零与二次构建增量跳过。
#[test]
fn fulltext_background_build_progress_guard_and_incremental_skip() {
    let dir = temp_dir("inc");
    let pdf1 = write_pdf(&dir, "a.pdf", "AlphaWaveToken");
    let pdf2 = write_pdf(&dir, "b.pdf", "BetaModeToken");
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.import_local_files(&[pdf1, pdf2]);
    state.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));

    let fx_start = state.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    assert!(state.view.settings.pdf_index_running);
    assert_eq!(state.view.settings.pdf_index_total, 2);
    assert!(fx_start.toast.as_deref().unwrap_or("").contains("后台开始构建"));
    let fx_guard = state.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    assert!(fx_guard.toast.as_deref().unwrap_or("").contains("请先取消"));

    let fx_done = state.wait_for_background_jobs(Duration::from_secs(10));
    assert!(!state.view.settings.pdf_index_running);
    assert_eq!(state.view.settings.pdf_index_done, 2);
    assert!(fx_done.toast.as_deref().unwrap_or("").contains("已建 2 份"));

    // 二次全库构建应跳过未变更附件
    state.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    let fx_skip = state.wait_for_background_jobs(Duration::from_secs(10));
    assert!(fx_skip.toast.as_deref().unwrap_or("").contains("跳过未变更 2 份"));
    drop(state);
    let _ = fs::remove_dir_all(&dir);
}

/// 验证全选多篇后右键单行「构建全文索引」覆盖全部已选文献且支持中途取消。
#[test]
fn multiselect_right_click_batches_all_checked_and_supports_cancel() {
    let dir = temp_dir("bulk");
    let pdfs: Vec<PathBuf> = (0..4)
        .map(|i| write_pdf(&dir, &format!("p{i}.pdf"), &format!("UniqueBulkToken{i}")))
        .collect();
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.import_local_files(&pdfs);
    state.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    state.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    assert_eq!(state.view.gov.checked_ids.len(), 4);

    let first_id = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::BuildPaperFulltext(first_id.clone()));
    assert!(state.view.settings.pdf_index_running);
    assert_eq!(state.view.settings.pdf_index_total, 4);
    state.wait_for_background_jobs(Duration::from_secs(10));
    assert!(!state.view.settings.pdf_index_running);

    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("UniqueBulkToken3".into()));
    assert_eq!(state.view.visible_papers.len(), 1);

    // 验证取消动作不会卡死且能安全结束
    state.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    state.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    state.dispatch(UiAction::Settings(SettingsAction::CancelFulltextIndex));
    state.wait_for_background_jobs(Duration::from_secs(10));
    assert!(!state.view.settings.pdf_index_running);
    drop(state);
    let _ = fs::remove_dir_all(&dir);
}
