//! LitBoard 纯 Rust 应用组合根库导出、后端能力集成与回归测试。

#![forbid(unsafe_code)]

mod actions_library;
mod actions_tools;
mod agent_actions;
mod agent_commands;
pub mod agent_runtime;
pub mod ai_provider_probe;
pub mod app_settings;
pub mod attachment_ops;
mod auto_housekeeping;
mod auto_fulltext;
pub mod cred_vault;
pub mod data_bootstrap;
pub mod epub_ops;
pub mod excerpt_sync;
mod export_file;
mod export_scope;
mod folder_ops;
mod fulltext_bg;
mod governance_extra_ops;
mod governance_merge;
mod governance_ops;
pub mod governance_scan;
pub mod legacy_browser_storage;
mod legacy_dpapi;
pub mod legacy_electron_cfg;
pub mod live_bridge;
mod live_bridge_backend;
mod live_dispatch;
pub mod live_docx;
pub mod live_enrich;
mod live_enrich_http;
mod live_events;
pub mod live_graph;
pub mod live_oa_pdf;
pub mod live_update;
pub mod live_word;
pub mod live_word_transport;
mod note_advanced_ops;
mod source_link;
mod file_link;
mod agent_link_projection;
pub mod ocr_ort_bridge;
pub mod pdf_direct_import;
pub mod projection;
mod rich_note;
pub mod reader_note_export;
mod reader_ops;
pub mod reader_services;
mod reader_workbench_ops;
pub mod research_bridge;
pub(crate) mod research_storage;
mod research_view_ops;
pub mod runner;
pub mod screenshot;
pub mod settings_bg;
mod settings_dispatch;
mod settings_integ_dispatch;
pub mod settings_ops;
mod settings_ops_extra;
pub mod settings_probes;
pub mod settings_projection;
mod settings_sync_dispatch;
pub mod settings_webdav;
pub mod smoke;
pub mod state;
mod state_init;
mod workspace_ops;
mod workspace_note_ops;
pub mod synthetic;
pub mod tools_bridge;
mod webdav_client;
pub mod zotero_cloud_job;

pub use runner::LitBoardApp;
pub use screenshot::export_visual_screenshots;
pub use smoke::{SmokeReport, run_headless_smoke};
pub use state::{AppState, DispatchEffects};
pub use synthetic::{build_synthetic_folders, build_synthetic_papers, build_synthetic_workspace};

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{Context, Key, Offscreen};
    use litboard_ui::{CitationStyle, EditPaperDraft, ExportFormat, UiAction, litboard_light_theme};

    #[test]
    fn cpui_stage1_headless_keyboard_mouse_smoke_and_perf() {
        let report = run_headless_smoke().expect("headless smoke should succeed");
        assert!(report.interactions_ok);
        assert_eq!(report.rendered_pixels, 1280 * 820);
        assert_eq!(report.remaining_papers, 35);
        assert!(report.first_frame_ms < 2000.0, "first frame too slow: {}", report.first_frame_ms);
        assert!(report.large_50k_scroll_frame_ms < 500.0, "50k scroll too slow: {}", report.large_50k_scroll_frame_ms);
    }

    #[test]
    fn overlay_key_isolation_prevents_dialog_id_drift_on_rapid_frames() {
        litboard_ui::install_translations();
        let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(litboard_light_theme());
        let mut app = LitBoardApp::with_synthetic_count(12);
        ctx.frame(&mut target, &mut app);
        for round in 0..10 {
            app.state.dispatch(UiAction::ToggleDetailDrawer(true));
            ctx.frame(&mut target, &mut app);
            ctx.input.push_key(Key::Escape);
            ctx.frame(&mut target, &mut app);
            app.state.dispatch(UiAction::OpenSettings);
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            ctx.input.push_key(Key::Escape);
            ctx.frame(&mut target, &mut app);
            ctx.frame(&mut target, &mut app);
            assert!(!app.state.view.settings_open, "settings re-opened on round {round}");
            assert!(!app.state.view.detail_drawer_open, "detail still open on round {round}");
        }
    }

    /// 系统模式首帧同步暗色主题。
    #[test]
    fn system_dark_mode_syncs_palette_to_prevent_white_on_white() {
        litboard_ui::install_translations();
        let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(litboard_ui::litboard_dark_theme());
        let mut app = LitBoardApp::with_synthetic_count(12);
        app.state.view.settings.theme_id = "auto".into();
        ctx.set_system_dark(true);
        assert!(!app.state.view.theme_preset.is_dark());
        ctx.frame(&mut target, &mut app);
        assert!(app.state.view.theme_preset.is_dark(), "dark OS theme must auto-sync dark palette");
    }

    #[test]
    fn app_state_runs_against_real_sqlite_library_and_persists_full_mutations() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("time").as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-app-real-{stamp}"));
        let mut svc = litboard_library::WorkspaceService::open(&dir, &dir).expect("open");
        svc.import_bibtex_text(r#"@article{a2025, title={Real SQLite Paper}, author={Chen, Wei}, year={2025}, doi={10.1000/r}}"#);
        svc.save_incremental().expect("save");
        drop(svc);

        let mut state = AppState::open_library(&dir, &dir).expect("app open");
        assert_eq!(state.view.visible_papers.len(), 1);
        let id = state.view.visible_papers[0].id.clone();

        state.dispatch(UiAction::CreateFolder { name: "深度学习".into(), parent_id: String::new() });
        assert_eq!(state.view.folders.len(), 1);
        state.dispatch(UiAction::CreateNote { paper_id: id.clone(), title: "实验笔记".into(), content: "收敛稳定".into() });
        assert_eq!(state.view.selected_paper_notes.len(), 1);
        state.dispatch(UiAction::SavePaperEdits(EditPaperDraft {
            paper_id: Some(id.clone()), title: "Updated Paper".into(), authors: "Chen, Wei".into(),
            year: "2025".into(), venue: "Nature".into(), doi: "10.1000/r".into(),
            tags: "Rust, SQLite".into(), notes: "核心结论".into(), ..EditPaperDraft::default()
        }));
        let fx_cite = state.dispatch(UiAction::CopyFormattedCitation(id.clone(), CitationStyle::Gbt7714));
        assert!(fx_cite.clipboard.is_some());
        state.dispatch(UiAction::SelectExportFormat(ExportFormat::Ris));
        assert!(state.view.export_preview.contains("Updated Paper"));
        let sample_txt = dir.join("notes.txt");
        let _ = std::fs::write(&sample_txt, "multimodal txt payload");
        state.dispatch(UiAction::AttachAgentPaths(vec![sample_txt.to_string_lossy().into_owned()]));
        assert_eq!(state.view.agent.pending_attachments.len(), 1);
        state.dispatch(UiAction::SendAgentPrompt("总结这篇文章并附公式".into()));
        assert!(state.view.agent.messages.len() >= 2);
        assert!(state.view.agent.saved_attachment_count >= 1);
        state.dispatch(UiAction::ConfirmDeletePaper(id));
        assert_eq!(state.view.visible_papers.len(), 0);
        drop(state);

        let reopened = AppState::open_library(&dir, &dir).expect("reopen");
        assert_eq!(reopened.view.visible_papers.len(), 0);
        assert_eq!(reopened.view.folders.len(), 1);
        assert_eq!(reopened.view.stats.trash_count, 1);
        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
