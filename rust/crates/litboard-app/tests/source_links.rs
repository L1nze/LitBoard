//! 使用隔离库验证出处链接导航。

#[path = "source_links/interaction.rs"]
mod source_link_interaction;
#[path = "source_links/sessions.rs"]
mod source_link_sessions;

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_platform::parse_litboard_url;
use serde_json::json;
use std::path::Path;

/// 登记主附件和可区分的双页次附件。
fn seed(root: &Path) {
    let mut store = WorkspaceService::open(root, root).unwrap();
    let first = root.join("primary.pdf");
    let second = root.join("supplement.pdf");
    let sample = |name| SamplePageSpec::new(480., 640., &[name]);
    std::fs::write(&first, build_sample_pdf("Primary", &[sample("Primary")], &[])).unwrap();
    let pages = [sample("SupplementOne"), sample("SupplementTwo")];
    std::fs::write(&second, build_sample_pdf("Supplement", &pages, &[])).unwrap();
    store.upsert_paper(serde_json::from_value(json!({
        "id": "source", "title": "Source",
        "attachments": [
            {"id":"main", "kind":"pdf", "path":first},
            {"id":"extra", "kind":"pdf", "path":second}
        ],
        "pdfAnnotations": [
            {"id":"legacy", "type":"highlight", "color":"#ff0", "createdAt":1, "updatedAt":1,
                "position":{"pageIndex":0, "rects":[[70,200,120,220]]}},
            {"id":"ann_second", "attachmentId":"extra", "type":"underline", "color":"#345678",
                "createdAt":2, "updatedAt":2, "position":{"pageIndex":1, "rects":[[72,140,240,158]]}}
        ]
    })).unwrap());
    store.save_incremental().unwrap().into_result().unwrap();
}

/// 验证系统深链的实际标签和页内容。
#[test]
fn opens_second_page_of_secondary_pdf() {
    let root = test_root();
    seed(root.path());
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    let target = parse_litboard_url("litboard://open/paper/source?attachment=extra&page=2").unwrap();
    state.apply_deep_link(&target);
    let tab = state.view.reader_tabs.first().expect("应打开目标阅读标签");
    assert_eq!(tab.attachment_id, "extra");
    assert_eq!((tab.page_index, tab.page_jump_input.as_str()), (1, "2"));
    assert!(tab.page_text.contains("SupplementTwo"));
}

/// 无效链接不会切换到错误附件或页面。
#[test]
fn missing_annotations_fall_back_but_bad_targets_do_not_open() {
    use litboard_ui::{UiAction, ai_state::AgentAction};
    let root = test_root();
    seed(root.path());
    let mut state = AppState::open_library(root.path(), root.path()).unwrap();
    let mut jump = |url: &str| state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(url.into()))).toast.unwrap_or_default();
    assert!(jump("litboard://open/paper/source?attachment=missing&page=1").contains("指定附件"));
    assert!(jump("litboard://open/paper/source?attachment=extra&page=60").contains("超出范围"));
    assert!(jump("litboard://open/paper/source?att=%2Fbad&page=1").contains("无效"));
    assert!(state.view.reader_tabs.is_empty());
    let fx = state.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(
        "litboard://paper/source?ann=gone&attachment=extra&page=2".into(),
    )));
    assert!(fx.toast.unwrap().contains("来源批注已删除"));
    let tab = &state.view.reader_tabs[0];
    assert_eq!((tab.attachment_id.as_str(), tab.page_index), ("extra", 1));
    assert!(tab.source_focus.is_none());
}

/// 在本轮证据目录内创建隔离库。
fn test_root() -> tempfile::TempDir {
    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.tmp/solFix20261224/evidence/links");
    std::fs::create_dir_all(&evidence).unwrap();
    tempfile::tempdir_in(evidence.canonicalize().unwrap()).unwrap()
}
