//! LitBoard 纯 Rust 应用组合根库导出与阶段 1 端到端烟测。

#![forbid(unsafe_code)]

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
}
