//! 查重身份、完整合并及撤销的隔离 SQLite 回归。

use super::{make_paper, temp_lib_dir};
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::{
    AnnotationSnapshot, AttachmentSnapshot, FolderSnapshot, NoteSnapshot, PaperSnapshot,
};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::{GovAction, UiAction};
use std::path::Path;

/// 验证查重分组、合并无损持久化及重开后合并撤销。
#[test]
fn dedupe_scan_lossless_merge_and_undo_persist_across_reopen() {
    let dir = temp_lib_dir("dedupe");
    seed(&dir);
    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    state.dispatch(UiAction::Governance(GovAction::OpenDedupe));
    assert_eq!(state.view.gov.dedupe_groups.len(), 2);
    let keep_id = PaperId::new("p_dup_1").expect("id");
    let dup_id = PaperId::new("p_dup_2").expect("id");
    state.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: keep_id.clone(),
        dup_ids: vec![dup_id],
    }));
    drop(state);
    assert_merged(&dir, keep_id);
    assert_undo(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 写入查重测试所需文件夹、重复文献及笔记。
fn seed(dir: &Path) {
    let mut svc = WorkspaceService::open(dir, dir).expect("open svc");
    for (id, name) in [("f1", "F1"), ("f2", "F2")] {
        svc.upsert_folder(FolderSnapshot {
            id: id.into(),
            name: name.into(),
            parent_id: String::new(),
            sort_index: if id == "f1" { 0 } else { 1 },
            updated_at: 1,
            deleted_at: None,
        });
    }
    seed_papers(&mut svc);
    seed_note(&mut svc);
    svc.save_incremental().expect("seed save");
}

/// 写入两组具有相同DOI身份的重复文献。
fn seed_papers(svc: &mut WorkspaceService) {
    let (p1, p2) = duplicate_pair();
    // 第二个独立撤销正例也按旧版 DOI 身份构造。
    let p3 = make_paper(
        "p_ty_1",
        "Graph Neural Networks: A Survey!",
        &["Li, Ming"],
        Some(2024),
        "10.1000/dup2",
    );
    let p4 = make_paper(
        "p_ty_2",
        "graph neural networks a survey",
        &["Li, Ming"],
        Some(2024),
        "10.1000/dup2",
    );
    for p in [p1, p2, p3, p4] {
        svc.upsert_paper(p);
    }
}

/// 为待合并重复项添加关联笔记。
fn seed_note(svc: &mut WorkspaceService) {
    svc.upsert_note(NoteSnapshot {
        id: "n_dup_2".into(),
        paper_id: "p_dup_2".into(),
        source_library_id: None,
        zotero_key: None,
        title: "重复项笔记".into(),
        content: "无损保留内容".into(),
        format: "markdown".into(),
        source_markdown: None,
        source_html: None,
        source_meta: None,
        assets: None,
        created_at: 20,
        updated_at: 20,
        deleted_at: None,
    });
}

/// 构造DOI等价且含互补字段的重复文献对。
fn duplicate_pair() -> (PaperSnapshot, PaperSnapshot) {
    let mut p1 = make_paper(
        "p_dup_1",
        "Local First Rust Architecture",
        &["Chen, Wei"],
        Some(2025),
        "10.1000/dup1",
    );
    p1.tags = vec!["Rust".into()];
    p1.folder_ids = vec!["f1".into()];
    p1.attachments.push(sample_attachment());
    let mut p2 = make_paper(
        "p_dup_2",
        "Local First Rust Architecture (Preprint)",
        &["Chen, Wei"],
        Some(2025),
        "https://doi.org/10.1000/DUP1",
    );
    p2.tags = vec!["SQLite".into()];
    p2.folder_ids = vec!["f2".into()];
    p2.abstract_text = "Merged abstract content".into();
    let ann: AnnotationSnapshot = serde_json::from_str(r##"{
        "id":"ann_dup","attachmentId":"att_2","type":"highlight","color":"#ffd400","text":"important finding",
        "comment":"key","position":{"pageIndex":0,"rects":[[0,0,1,1]]},"createdAt":10,"updatedAt":10
    }"##).expect("ann");
    p2.pdf_annotations.push(ann);
    (p1, p2)
}

/// 构造具有指纹的合成PDF附件记录。
fn sample_attachment() -> AttachmentSnapshot {
    AttachmentSnapshot {
        id: AttachmentId::new("att_1").expect("att"),
        kind: "pdf".into(),
        file_name: "a.pdf".into(),
        path: "a.pdf".into(),
        fingerprint: "a".repeat(64),
        cloud_name: String::new(),
        sync_signature: String::new(),
        source_library_id: String::new(),
        zotero_key: None,
        cloud_hash: None,
        cloud_size: None,
        added_at: 1,
    }
}

/// 重开核对合并保留标签、归属、摘要、批注和笔记。
fn assert_merged(dir: &Path, keep_id: PaperId) {
    let mut reopened = AppState::open_library(dir, dir).expect("reopen after merge");
    assert_eq!(reopened.view.stats.total_active, 3);
    assert_eq!(reopened.view.stats.trash_count, 1);
    let kept = reopened
        .view
        .visible_papers
        .iter()
        .find(|p| p.id == keep_id)
        .expect("kept");
    assert!(kept.tags.contains(&"Rust".to_owned()) && kept.tags.contains(&"SQLite".to_owned()));
    assert!(
        kept.folder_ids.contains(&"f1".to_owned()) && kept.folder_ids.contains(&"f2".to_owned())
    );
    assert_eq!(kept.abstract_text, "Merged abstract content");
    assert_eq!(kept.annotations.len(), 1);
    reopened.dispatch(UiAction::SelectPaper(Some(keep_id)));
    assert!(
        reopened
            .view
            .selected_paper_notes
            .iter()
            .any(|n| n.content.contains("无损保留内容"))
    );
}

/// 重开执行另一组文献合并并核对一次撤销结果。
fn assert_undo(dir: &Path) {
    let mut undo_state = AppState::open_library(dir, dir).expect("reopen for undo");
    let ty1 = PaperId::new("p_ty_1").expect("ty1");
    let ty2 = PaperId::new("p_ty_2").expect("ty2");
    undo_state.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: ty1,
        dup_ids: vec![ty2],
    }));
    assert_eq!(undo_state.view.stats.total_active, 2);
    undo_state.dispatch(UiAction::Undo);
    assert_eq!(undo_state.view.stats.total_active, 3);
}
