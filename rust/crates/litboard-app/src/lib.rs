//! LitBoard 纯 Rust 应用组合根库导出与阶段 1 端到端烟测。

#![forbid(unsafe_code)]

pub mod projection;
pub mod runner;
pub mod smoke;
pub mod state;
pub mod synthetic;

pub use runner::LitBoardApp;
pub use smoke::{SmokeReport, run_headless_smoke};
pub use state::{AppState, DispatchEffects};
pub use synthetic::{build_synthetic_folders, build_synthetic_papers};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpui_stage1_headless_keyboard_mouse_smoke_and_perf() {
        let report = run_headless_smoke().expect("stage 1 headless smoke should succeed");
        assert!(report.interactions_ok);
        assert_eq!(report.rendered_pixels, 1280 * 820);
        assert_eq!(report.remaining_papers, 35);
        assert!(report.first_frame_ms < 2000.0, "first frame too slow: {}", report.first_frame_ms);
        assert!(report.large_50k_scroll_frame_ms < 500.0, "50k scroll frame too slow: {}", report.large_50k_scroll_frame_ms);
    }

    #[test]
    fn app_state_runs_against_real_sqlite_library_and_persists_deletes() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("time").as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-app-real-{stamp}"));
        let mut svc = litboard_library::WorkspaceService::open(&dir, &dir).expect("open");
        svc.import_bibtex_text(r#"@article{a2025, title={Real SQLite Paper}, author={Chen, Wei}, year={2025}, doi={10.1000/r}}"#);
        svc.save_incremental().expect("save");
        drop(svc);

        let mut state = AppState::open_library(&dir, &dir).expect("app open");
        assert_eq!(state.view.visible_papers.len(), 1);
        state.dispatch(litboard_ui::UiAction::SearchChanged("year>=2025".into()));
        assert_eq!(state.view.visible_papers.len(), 1);
        let id = state.view.visible_papers[0].id.clone();
        state.dispatch(litboard_ui::UiAction::ConfirmDeletePaper(id));
        assert_eq!(state.view.visible_papers.len(), 0);
        drop(state);

        let reopened = AppState::open_library(&dir, &dir).expect("reopen");
        assert_eq!(reopened.view.visible_papers.len(), 0);
        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
