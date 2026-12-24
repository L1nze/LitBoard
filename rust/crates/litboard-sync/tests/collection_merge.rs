//! 验证跨设备文献集合的三方合并与逐项裁决。

use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_sync::{ConflictChoice, SyncMode, SyncPlan, SyncPlanInput, apply_sync_plan, create_sync_plan};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 构造与旧版对照相同的标签及批注样本。
fn sample() -> Value {
    json!({"id":"shared","title":"Shared","addedAt":10,"updatedAt":100,
        "tags":[],"pdfAnnotations":[],"attachments":[{"id":"a","kind":"pdf","fileName":"p.pdf"}]})
}

/// 生成最小可用的合成批注。
fn annotation(id: &str, attachment: &str, text: &str) -> Value {
    json!({"id":id,"attachmentId":attachment,"type":"highlight","text":text,
        "color":"#ff0000","position":{"pageIndex":0,"rects":[[1,2,3,4]]},
        "createdAt":100,"updatedAt":150})
}

/// 将合成文献转为工作区。
fn workspace(paper: Value) -> WorkspaceSnapshot {
    serde_json::from_value(json!({"papers":[paper]})).unwrap()
}

/// 使用固定时间生成三方计划。
fn plan(base: &Value, local: &Value, remote: &Value) -> SyncPlan {
    create_sync_plan(&SyncPlanInput { base: Some(workspace(base.clone())), local: workspace(local.clone()),
        remote: workspace(remote.clone()), mode: SyncMode::Sync, now: 200, remote_etag: None,
        pins: BTreeMap::new() })
}

/// 独立标签和批注增量应自动合并。
#[test]
fn concurrent_legacy_sample() {
    let base = sample();
    let (mut local, mut remote) = (base.clone(), base.clone());
    local["tags"] = json!(["A"]);
    local["pdfAnnotations"] = json!([annotation("annA", "a", "textA")]);
    remote["tags"] = json!(["B"]);
    remote["pdfAnnotations"] = json!([annotation("annB", "a", "textB")]);
    let plan = plan(&base, &local, &remote);
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    for paper in [&applied.local_workspace.papers[0], &applied.cloud_workspace.papers[0]] {
        assert_eq!(paper.tags, ["A", "B"]);
        assert_eq!(annotation_ids(paper), ["annA", "annB"]);
    }
}

/// 提取批注标识用于集合断言。
fn annotation_ids(paper: &PaperSnapshot) -> Vec<&str> {
    paper.pdf_annotations.iter().map(|a| a.id.as_str()).collect()
}

/// 相同内容复核应采用较新的时间戳。
#[test]
fn equal_content_keeps_newer_timestamp() {
    let base = sample();
    let mut remote = base.clone();
    remote["updatedAt"] = json!(1798076545181_i64);
    let plan = plan(&base, &base, &remote);
    let applied = apply_sync_plan(&plan, &BTreeMap::<String, ConflictChoice>::new(), false).unwrap();
    assert_eq!(applied.local_workspace.papers[0].updated_at, 1798076545181);
    assert_eq!(applied.cloud_workspace.papers[0].updated_at, 1798076545181);
}

/// 两侧集合删除与新增都必须保留。
#[test]
fn set_membership_merges_additions_and_removals() {
    let mut base = sample();
    let (mut local, mut remote) = (base.clone(), base.clone());
    for key in ["tags", "folderIds", "relatedIds", "researchIds"] {
        base[key] = json!(["keep", "removeL", "removeR"]);
        local[key] = json!(["keep", "removeR", "newL", "newL"]);
        remote[key] = json!(["keep", "removeL", "newR"]);
    }
    let plan = plan(&base, &local, &remote);
    assert!(plan.conflicts.is_empty());
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    let paper = &applied.local_workspace.papers[0];
    for members in [&paper.tags, &paper.folder_ids, &paper.related_ids, &paper.research_ids] {
        assert_eq!(members, &["keep", "newL", "newR"]);
    }
}

/// 同标识附件变更可逐项裁决并保留其他变更。
#[test]
fn attachment_edits_deletions_and_conflicts() {
    let (base, local, remote) = attachment_sides();
    let plan = plan(&base, &local, &remote);
    let fields: Vec<_> = plan.conflicts.iter().map(|c| (c.field.as_deref().unwrap(), c.deleted_by.as_deref())).collect();
    assert_eq!(fields, [("attachments#same", None), ("attachments#deleteR", Some("remote")),
        ("attachments#deleteL", Some("local"))]);
    assert!(apply_sync_plan(&plan, &BTreeMap::new(), false).is_err());
    let choices = plan.conflicts.iter().map(|c| (c.conflict_id.clone(), ConflictChoice::Local)).collect();
    let applied = apply_sync_plan(&plan, &choices, false).unwrap();
    let l = &applied.local_workspace.papers[0];
    let r = &applied.cloud_workspace.papers[0];
    assert_eq!(attachment_names(l), ["local.pdf", "editL.pdf", "editR.pdf", "local-added.pdf", "remote-added.pdf"]);
    assert_eq!(attachment_names(r), ["remote.pdf", "editR.pdf", "local-added.pdf", "remote-added.pdf", "editDeletedL.pdf"]);
    assert_eq!(l.pdf_file_name, "local.pdf");
    assert_eq!(r.pdf_file_name, "remote.pdf");
    assert_eq!(l.attachments[0].path, "local/path.pdf");
    assert_eq!(l.pdf_path, "local/path.pdf");
    assert!(applied.pins.contains_key("papers:shared"));
    assert!(applied.envelope.papers[0].attachments.iter().all(|a| a.path.is_empty()));
    let next = create_sync_plan(&SyncPlanInput { base: Some(applied.cloud_workspace.clone()),
        local: applied.local_workspace.clone(), remote: applied.cloud_workspace, mode: SyncMode::Sync,
        now: 300, remote_etag: None, pins: applied.pins });
    assert!(next.conflicts.is_empty() && next.active_pins.contains_key("papers:shared"));
}

/// 生成相同标识附件的多种并发变更。
fn attachment_sides() -> (Value, Value, Value) {
    let mut base = sample();
    base["attachments"] = json!([attachment("same", "base.pdf"), attachment("deleteL", "deleteL.pdf"),
        attachment("deleteR", "deleteR.pdf"), attachment("unchangedDelete", "gone.pdf"), attachment("editR", "baseR.pdf")]);
    let (mut local, mut remote) = (base.clone(), base.clone());
    local["attachments"] = json!([attachment("same", "local.pdf"), attachment("deleteR", "editL.pdf"),
        attachment("unchangedDelete", "gone.pdf"), attachment("editR", "baseR.pdf"), attachment("newL", "local-added.pdf")]);
    local["attachments"][0]["path"] = json!("local/path.pdf");
    remote["attachments"] = json!([attachment("same", "remote.pdf"), attachment("deleteL", "editDeletedL.pdf"),
        attachment("editR", "editR.pdf"), attachment("newR", "remote-added.pdf")]);
    base["pdfFileName"] = json!("base.pdf");
    local["pdfFileName"] = json!("local.pdf");
    remote["pdfFileName"] = json!("remote.pdf");
    (base, local, remote)
}

/// 构造合成 PDF 附件。
fn attachment(id: &str, name: &str) -> Value {
    json!({"id":id,"kind":"pdf","fileName":name})
}

/// 提取附件文件名用于断言。
fn attachment_names(paper: &PaperSnapshot) -> Vec<&str> {
    paper.attachments.iter().map(|a| a.file_name.as_str()).collect()
}

/// 批注跨附件同标识分歧必须明确选择。
#[test]
fn same_annotation_id_on_different_attachments() {
    let mut base = sample();
    base["attachments"] = json!([attachment("a", "a.pdf"), attachment("b", "b.pdf")]);
    let (mut local, mut remote) = (base.clone(), base.clone());
    let mut snapshot = annotation("same", "a", "local");
    snapshot["type"] = json!("snapshot");
    snapshot["imagePath"] = json!("local/snapshot.png");
    local["pdfAnnotations"] = json!([snapshot, annotation("local", "a", "other")]);
    remote["pdfAnnotations"] = json!([annotation("same", "b", "remote"), annotation("remote", "b", "other")]);
    remote["pdfAnnotations"][0]["type"] = json!("snapshot");
    let plan = plan(&base, &local, &remote);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].field.as_deref(), Some("pdfAnnotations#same"));
    for choice in [ConflictChoice::Local, ConflictChoice::Remote] {
        let choices = BTreeMap::from([(plan.conflicts[0].conflict_id.clone(), choice)]);
        let applied = apply_sync_plan(&plan, &choices, false).unwrap();
        let p = &applied.local_workspace.papers[0];
        assert_eq!(annotation_ids(p), ["same", "local", "remote"]);
        let (attachment, path) = if choice == ConflictChoice::Local { ("a", Some("local/snapshot.png")) } else { ("b", None) };
        assert_eq!(p.pdf_annotations[0].attachment_id, attachment);
        assert_eq!(p.pdf_annotations[0].image_path.as_deref(), path);
        assert_eq!(applied.cloud_workspace.papers[0].pdf_annotations[0].attachment_id, "b");
    }
}

/// 批注删除与编辑分歧可独立选择。
#[test]
fn annotation_deletion_and_independent_edits() {
    let mut base = sample();
    base["pdfAnnotations"] = json!([annotation("deleteL", "a", "base"), annotation("deleteR", "a", "base"),
        annotation("gone", "a", "base"), annotation("edit", "a", "base")]);
    let (mut local, mut remote) = (base.clone(), base.clone());
    local["pdfAnnotations"] = json!([annotation("deleteR", "a", "local edit"),
        annotation("gone", "a", "base"), annotation("edit", "a", "base"), annotation("newL", "a", "local")]);
    remote["pdfAnnotations"] = json!([annotation("deleteL", "a", "remote edit"),
        annotation("edit", "a", "remote update"), annotation("newR", "a", "remote")]);
    let plan = plan(&base, &local, &remote);
    assert_eq!(plan.conflicts.len(), 2);
    let choices = plan.conflicts.iter().map(|c| {
        let (field, choice) = match c.deleted_by.as_deref() {
            Some("local") => ("pdfAnnotations#deleteL", ConflictChoice::Remote),
            Some("remote") => ("pdfAnnotations#deleteR", ConflictChoice::Local),
            _ => panic!("missing deletion side"),
        };
        assert_eq!(c.field.as_deref(), Some(field));
        (c.conflict_id.clone(), choice)
    }).collect();
    let applied = apply_sync_plan(&plan, &choices, false).unwrap();
    let local = &applied.local_workspace.papers[0];
    let cloud = &applied.cloud_workspace.papers[0];
    assert_eq!(annotation_ids(local), ["deleteR", "edit", "newL", "newR", "deleteL"]);
    assert_eq!(annotation_ids(cloud), ["edit", "newL", "newR", "deleteL"]);
    assert_eq!(local.pdf_annotations[1].text, "remote update");
}

/// 并发合并的更新时间在设备轮换中不再增长。
#[test]
fn merged_timestamp_stays_stable_after_convergence() {
    let base = sample();
    let (mut local, mut remote) = (base.clone(), base.clone());
    local["tags"] = json!(["A"]);
    local["updatedAt"] = json!(300);
    remote["relatedIds"] = json!(["B"]);
    remote["updatedAt"] = json!(400);
    let merged = apply_sync_plan(&plan(&base, &local, &remote), &BTreeMap::new(), false).unwrap();
    assert_eq!(merged.local_workspace.papers[0].updated_at, 400);
    let next = create_sync_plan(&SyncPlanInput { base: Some(workspace(base)), local: workspace(local),
        remote: merged.cloud_workspace.clone(), mode: SyncMode::Sync, now: 500, remote_etag: None,
        pins: BTreeMap::new() });
    assert!(next.conflicts.is_empty());
    let converged = apply_sync_plan(&next, &BTreeMap::new(), false).unwrap();
    assert_eq!(converged.envelope, merged.envelope);
    let next = create_sync_plan(&SyncPlanInput { base: Some(converged.cloud_workspace.clone()),
        local: converged.local_workspace, remote: converged.cloud_workspace, mode: SyncMode::Sync,
        now: 600, remote_etag: None, pins: BTreeMap::new() });
    let again = apply_sync_plan(&next, &BTreeMap::new(), false).unwrap();
    assert_eq!(again.envelope, merged.envelope);
}

/// 对象数组中重复标识只保留首条记录。
#[test]
fn equal_arrays_are_deduplicated() {
    let mut base = sample();
    base["attachments"] = json!([attachment("a", "first.pdf"), attachment("a", "second.pdf")]);
    base["pdfAnnotations"] = json!([annotation("ann", "a", "first"), annotation("ann", "a", "second")]);
    let plan = plan(&base, &base, &base);
    let applied = apply_sync_plan(&plan, &BTreeMap::new(), false).unwrap();
    assert_eq!(attachment_names(&applied.local_workspace.papers[0]), ["first.pdf"]);
    assert_eq!(annotation_ids(&applied.local_workspace.papers[0]), ["ann"]);
    assert_eq!(applied.local_workspace.papers[0].pdf_annotations[0].text, "first");
}
