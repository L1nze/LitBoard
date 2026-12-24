//! 文献库治理与批量操作真实 SQLite 重启持久化集成测试。
//! 覆盖查重无损合并与撤销、作者合并、标签管理/改色、批量编辑、相关文献互链、查询构建器、CSV 与通知中心。

#![forbid(unsafe_code)]

use cpui::{Context, Key, Offscreen};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_types::PaperId;
use litboard_ui::{
    BulkEditDraft, ExportFormat, GovAction, LibraryScope, QueryCondRow, QueryField, QueryJoin,
    UiAction, build_query_expression,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时目录并在测试结束由调用方清理。
fn temp_lib_dir(tag: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos());
    std::env::temp_dir().join(format!("litboard-gov-{tag}-{nanos}-{seq}"))
}

/// 构造最小领域文献快照。
fn make_paper(id: &str, title: &str, authors: &[&str], year: Option<i64>, doi: &str) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{id}"}}"#)).expect("paper");
    p.title = title.to_owned();
    p.authors = authors.iter().map(|s| (*s).to_owned()).collect();
    p.year = year;
    p.doi = doi.to_owned();
    p.added_at = 1_000;
    p.updated_at = 1_000;
    p
}

#[path = "governance_persistence/dedupe.rs"]
mod dedupe;

#[test]
fn author_merge_and_tag_manager_persist_across_reopen() {
    let dir = temp_lib_dir("auth_tag");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    let mut p1 = make_paper("p_a1", "Paper One", &["Chen, Wei"], Some(2025), "");
    p1.tags = vec!["OldTag".into(), "MergeA".into(), "DropMe".into()];
    let mut p2 = make_paper("p_a2", "Paper Two", &["CHEN, WEI"], Some(2024), "");
    p2.tags = vec!["MergeB".into()];
    let mut p3 = make_paper("p_a3", "Paper Three", &["W. Chen"], Some(2023), "");
    p3.tags = vec!["OldTag".into()];
    for p in [p1, p2, p3] { svc.upsert_paper(p); }
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    state.dispatch(UiAction::Governance(GovAction::OpenAuthorMerge));
    assert_eq!(state.view.gov.author_groups.len(), 1);
    let variants: Vec<String> = state.view.gov.author_groups[0].variants.iter().map(|v| v.name.clone()).collect();
    assert_eq!(variants.len(), 3);
    state.dispatch(UiAction::Governance(GovAction::MergeAuthors {
        variants,
        canonical: "Chen, Wei".into(),
    }));
    state.dispatch(UiAction::Governance(GovAction::SetTagColor { tag: "OldTag".into(), color_hex: 0x059669 }));
    state.dispatch(UiAction::Governance(GovAction::RenameTag { from: "OldTag".into(), to: "RenamedTag".into() }));
    state.dispatch(UiAction::Governance(GovAction::MergeTags {
        sources: vec!["MergeA".into(), "MergeB".into()],
        target: "UnifiedTag".into(),
    }));
    state.dispatch(UiAction::Governance(GovAction::DeleteTag("DropMe".into())));
    drop(state);

    let reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert!(reopened.view.visible_papers.iter().all(|p| p.authors == "Chen, Wei"));
    let renamed = reopened.view.tags.iter().find(|t| t.name == "RenamedTag").expect("renamed tag");
    assert_eq!(renamed.count, 2);
    assert_eq!(renamed.color_hex, Some(0x059669));
    let unified = reopened.view.tags.iter().find(|t| t.name == "UnifiedTag").expect("unified tag");
    assert_eq!(unified.count, 2);
    assert!(!reopened.view.tags.iter().any(|t| t.name == "DropMe" || t.name == "OldTag"));
    drop(reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bulk_ops_related_links_query_builder_csv_and_issues_persist() {
    let dir = temp_lib_dir("bulk_rel");
    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    let p1 = make_paper("p_b1", "Alpha, \"Quoted\" Paper", &["Smith, Alice"], Some(2022), "10.1000/b1");
    let p2 = make_paper("p_b2", "Beta System Design", &["Doe, Bob"], Some(2025), "");
    svc.upsert_paper(p1);
    svc.upsert_paper(p2);
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    let id1 = PaperId::new("p_b1").expect("id1");
    let id2 = PaperId::new("p_b2").expect("id2");

    // 批量编辑与多选导出
    state.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    assert_eq!(state.view.gov.checked_ids.len(), 2);
    state.dispatch(UiAction::Governance(GovAction::ApplyBulkEdit(BulkEditDraft {
        status: "reading".into(), year: "2026".into(), clear_year: false,
        venue: "Nature".into(), clear_venue: false, rating: Some(5),
        add_tags: "BatchTag, Extra".into(), remove_tags: "Extra".into(),
    })));
    let fx_ris = state.dispatch(UiAction::Governance(GovAction::BulkExport(ExportFormat::Ris)));
    assert!(fx_ris.clipboard.is_some());

    // 双向相关文献互链
    state.dispatch(UiAction::Governance(GovAction::LinkRelatedPaper {
        source_id: id1.clone(),
        target_id: id2.clone(),
    }));

    // CSV 导出（UTF-8 BOM + 转义）
    let fx_csv = state.dispatch(UiAction::ExecuteExport(ExportFormat::Csv));
    let Some(litboard_platform::ClipboardAction::CopyText(csv)) = fx_csv.clipboard else {
        panic!("expected csv clipboard text");
    };
    assert!(csv.starts_with('\u{FEFF}'));
    assert!(csv.contains("\"Alpha, \"\"Quoted\"\" Paper\""));

    // 可视化查询构建器表达式求值
    let expr = build_query_expression(&[
        QueryCondRow { join: QueryJoin::And, field: QueryField::Year, op: ">=".into(), value: "2026".into() },
        QueryCondRow { join: QueryJoin::And, field: QueryField::Tag, op: "=".into(), value: "BatchTag".into() },
        QueryCondRow { join: QueryJoin::Not, field: QueryField::Missing, op: "=".into(), value: "doi".into() },
    ]);
    assert_eq!(expr, "year>=2026 AND tag:BatchTag AND !missing:doi");
    state.dispatch(UiAction::SearchChanged(expr));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.visible_papers[0].id, id1);
    state.dispatch(UiAction::ClearAllFilters);

    // 通知中心上限 20 条与清空
    for i in 0..25 {
        state.push_issue("warn", format!("warning #{i}"));
    }
    assert_eq!(state.view.gov.issues.len(), 20);
    state.dispatch(UiAction::Governance(GovAction::ClearIssues));
    assert!(state.view.gov.issues.is_empty());
    drop(state);

    // 重启验证批量编辑与双向互链持久化，再验证回收站批量恢复与彻底删除
    let mut reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert!(reopened.view.visible_papers.iter().all(|p| {
        p.status == "reading" && p.year == Some(2026) && p.venue == "Nature" && p.rating == 5
            && p.tags == vec!["BatchTag".to_owned()]
    }));
    reopened.dispatch(UiAction::SelectPaper(Some(id1.clone())));
    assert_eq!(reopened.view.gov.selected_related.len(), 1);
    assert_eq!(reopened.view.gov.selected_related[0].id, id2);
    reopened.dispatch(UiAction::SelectPaper(Some(id2.clone())));
    assert_eq!(reopened.view.gov.selected_related.len(), 1);
    assert_eq!(reopened.view.gov.selected_related[0].id, id1);

    reopened.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(id2.clone())));
    reopened.dispatch(UiAction::Governance(GovAction::BulkSoftDelete));
    assert_eq!(reopened.view.stats.trash_count, 1);
    reopened.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    reopened.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    reopened.dispatch(UiAction::Governance(GovAction::BulkRestore));
    assert_eq!(reopened.view.stats.trash_count, 0);
    reopened.dispatch(UiAction::SelectScope(LibraryScope::All));
    reopened.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(id2)));
    reopened.dispatch(UiAction::Governance(GovAction::BulkSoftDelete));
    reopened.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    reopened.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    reopened.dispatch(UiAction::Governance(GovAction::BulkPurge));
    assert_eq!(reopened.view.stats.total_active, 1);
    assert_eq!(reopened.view.stats.trash_count, 0);
    drop(reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn all_eight_governance_dialogs_render_and_dismiss_cleanly_in_offscreen() {
    litboard_ui::install_translations();
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(12);
    app.state.push_issue("error", "测试错误记录");
    ctx.frame(&mut target, &mut app);
    let openers: [fn(&mut LitBoardApp); 8] = [
        |a| { a.state.dispatch(UiAction::Governance(GovAction::SelectAllVisible)); a.state.view.gov.bulk_edit_open = true; },
        |a| { a.state.dispatch(UiAction::Governance(GovAction::OpenDedupe)); },
        |a| { a.state.dispatch(UiAction::Governance(GovAction::OpenAuthorMerge)); },
        |a| { a.state.dispatch(UiAction::Governance(GovAction::OpenTagManager)); },
        |a| { a.state.view.gov.query_builder_open = true; },
        |a| { a.state.view.gov.related_picker_open = true; },
        |a| { a.state.view.gov.shortcuts_open = true; },
        |a| { a.state.view.gov.issues_open = true; },
    ];
    for open in openers {
        open(&mut app);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(app.state.view.gov.any_dialog_open());
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(!app.state.view.gov.any_dialog_open(), "governance dialog failed to dismiss on Esc");
    }
}
