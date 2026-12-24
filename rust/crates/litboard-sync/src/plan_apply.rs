//! 同步计划应用：按用户决议产出本机与云端双工作区、同步信封与更新后的 pins。

use crate::SyncError;
use crate::envelope::{
    SyncEnvelope, create_sync_envelope, rebuild_tag_colors, reproject_primary_pdf, restore_local_note_fields,
    restore_local_paper_fields,
};
use crate::pins::{
    PinMap, apply_pins_to_workspace, extract_workspace_pins, merge_pin_maps, pin_key,
};
use crate::plan_merge::{apply_item_choice, deduplicate_paper_arrays};
use crate::plan::{
    ConflictChoice, EntityCollection, EntityPlan, EntityStatus, SyncConflict, SyncMode, SyncPlan,
};
use litboard_protocol::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot,
};
use serde_json::Value;
use std::collections::BTreeMap;

/// 应用同步计划后的完整结果。
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedSyncPlan {
    /// 写入本机的工作区（含本机路径回填与「采用本机」选择）。
    pub local_workspace: WorkspaceSnapshot,
    /// 上传至云端的工作区（被「采用本机」覆盖的实体维持远端值并受 pins 约束）。
    pub cloud_workspace: WorkspaceSnapshot,
    /// 可直接上传的 v6 同步信封。
    pub envelope: SyncEnvelope,
    /// 更新后的本机保留登记表。
    pub pins: PinMap,
    /// 未被决议的冲突列表（若为空则计划可提交）。
    pub unresolved: Vec<SyncConflict>,
    /// 已审阅的远端内容摘要。
    pub remote_hash: String,
}

/// 按用户决议应用同步计划；若存在未决冲突或未确认的批量删除保护则返回错误。
pub fn apply_sync_plan(
    plan: &SyncPlan,
    choices: &BTreeMap<String, ConflictChoice>,
    allow_bulk_delete: bool,
) -> Result<AppliedSyncPlan, SyncError> {
    if let Some(reason) = &plan.review_warning && !allow_bulk_delete {
        return Err(SyncError::GuardBlocked(reason.clone()));
    }
    if plan.bulk_delete_guard.triggered && !allow_bulk_delete {
        return Err(SyncError::GuardBlocked(format!(
            "远端有效文献将减少 {} 篇（阈值 {}），需用户明确确认",
            plan.bulk_delete_guard.removed_count, plan.bulk_delete_guard.threshold
        )));
    }
    let (local_ws, unresolved) = build_workspace_with_choices(plan, choices, false)?;
    if !unresolved.is_empty() {
        return Err(SyncError::GuardBlocked(format!(
            "仍有 {} 项同步冲突未决议",
            unresolved.len()
        )));
    }
    let inverted = invert_local_choices(choices);
    let (cloud_base, _) = build_workspace_with_choices(plan, &inverted, true)?;
    let extracted = extract_workspace_pins(&local_ws, &cloud_base, plan.now);
    let pins = merge_pin_maps(&plan.active_pins, &extracted);
    let cloud_workspace = apply_pins_to_workspace(&local_ws, &pins);
    let envelope = create_sync_envelope(&cloud_workspace);
    Ok(AppliedSyncPlan { local_workspace: local_ws, cloud_workspace, envelope, pins, unresolved,
        remote_hash: plan.remote_hash.clone() })
}

/// 将用户显式选择的「本机」翻转为「远端」，用于计算云端保留工作区。
fn invert_local_choices(
    choices: &BTreeMap<String, ConflictChoice>,
) -> BTreeMap<String, ConflictChoice> {
    choices.keys().map(|k| (k.clone(), ConflictChoice::Remote)).collect()
}

/// 根据冲突决议表拼装完整 `WorkspaceSnapshot`。
fn build_workspace_with_choices(
    plan: &SyncPlan,
    choices: &BTreeMap<String, ConflictChoice>,
    for_cloud: bool,
) -> Result<(WorkspaceSnapshot, Vec<SyncConflict>), SyncError> {
    let mut papers = Vec::new();
    let mut notes = Vec::new();
    let mut folders = Vec::new();
    let mut saved_searches = Vec::new();
    let mut tag_color_records = Vec::new();
    let mut unresolved = Vec::new();

    for entry in &plan.entities {
        let selected = resolve_entity_entry(plan, entry, choices, for_cloud, &mut unresolved);
        let Some(value) = selected else {
            continue;
        };
        push_typed_entity(
            entry.collection,
            value,
            entry.local.as_ref(),
            for_cloud,
            &mut papers,
            &mut notes,
            &mut folders,
            &mut saved_searches,
            &mut tag_color_records,
        )?;
    }
    let tag_colors = rebuild_tag_colors(&tag_color_records, &BTreeMap::new());
    Ok((
        WorkspaceSnapshot { papers, notes, folders, saved_searches, tag_colors, tag_color_records },
        unresolved,
    ))
}

/// 计算单个实体在决议后的最终 JSON 值。
fn resolve_entity_entry(
    plan: &SyncPlan,
    entry: &EntityPlan,
    choices: &BTreeMap<String, ConflictChoice>,
    for_cloud: bool,
    unresolved: &mut Vec<SyncConflict>,
) -> Option<Value> {
    if let Some(pin) = plan.active_pins.get(&pin_key(entry.collection, &entry.id)) {
        return if for_cloud { entry.cloud_remote.clone().or_else(|| pin.remote.clone()) }
            else { entry.local.clone().or_else(|| pin.local.clone()) };
    }
    if entry.conflicts.is_empty() {
        return match entry.status {
            EntityStatus::DeletedLocal if plan.mode != SyncMode::Restore => None,
            EntityStatus::DeletedRemote | EntityStatus::Absent => None,
            _ => entry.merged.clone(),
        };
    }
    apply_entry_conflicts(entry, choices, unresolved)
}

/// 将冲突决议应用到单个实体上。
fn apply_entry_conflicts(
    entry: &EntityPlan,
    choices: &BTreeMap<String, ConflictChoice>,
    unresolved: &mut Vec<SyncConflict>,
) -> Option<Value> {
    let mut selected = entry.merged.clone();
    for conflict in &entry.conflicts {
        let Some(&choice) = choices.get(&conflict.conflict_id) else {
            unresolved.push(conflict.clone());
            continue;
        };
        if let Some(field) = &conflict.field {
            if let Some(target) = selected.as_mut() {
                apply_field_choice(target, field, conflict, choice);
            }
        } else {
            selected = match choice {
                ConflictChoice::Local => entry.local.clone(),
                ConflictChoice::Remote => entry.cloud_remote.clone(),
            };
        }
    }
    selected
}

/// 应用标量或单个列表对象的用户决议。
fn apply_field_choice(target: &mut Value, field: &str, conflict: &SyncConflict, choice: ConflictChoice) {
    let picked = match choice {
        ConflictChoice::Local => conflict.local.clone(),
        ConflictChoice::Remote => conflict.remote.clone(),
    };
    if field.contains('#') && apply_item_choice(target, field, picked.clone()) {
        return;
    }
    if let Some(obj) = target.as_object_mut() {
        if let Some(v) = picked { obj.insert(field.to_owned(), v); } else { obj.remove(field); }
    }
}

/// 反序列化文献、去重并重投影附件字段。
fn typed_paper(mut value: Value, local_raw: Option<&Value>, for_cloud: bool) -> Result<PaperSnapshot, SyncError> {
    deduplicate_paper_arrays(&mut value);
    let mut paper: PaperSnapshot = serde_json::from_value(value)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !for_cloud && let Some(raw) = local_raw
        && let Ok(local) = serde_json::from_value::<PaperSnapshot>(raw.clone())
    {
        return Ok(restore_local_paper_fields(&paper, &local));
    }
    reproject_primary_pdf(&mut paper);
    Ok(paper)
}

/// 反序列化笔记并回填本机资产路径。
fn typed_note(value: Value, local_raw: Option<&Value>, for_cloud: bool) -> Result<NoteSnapshot, SyncError> {
    let mut note: NoteSnapshot = serde_json::from_value(value)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if !for_cloud && let Some(raw) = local_raw
        && let Ok(local) = serde_json::from_value::<NoteSnapshot>(raw.clone())
    {
        note = restore_local_note_fields(&note, &local);
    }
    Ok(note)
}

/// 将决议后的实体反序列化并回填路径。
#[allow(clippy::too_many_arguments)]
fn push_typed_entity(
    col: EntityCollection,
    value: Value,
    local_raw: Option<&Value>,
    for_cloud: bool,
    papers: &mut Vec<PaperSnapshot>,
    notes: &mut Vec<NoteSnapshot>,
    folders: &mut Vec<FolderSnapshot>,
    saved_searches: &mut Vec<SavedSearchSnapshot>,
    tag_color_records: &mut Vec<TagColorRecordSnapshot>,
) -> Result<(), SyncError> {
    let err = |e: serde_json::Error| SyncError::InvalidPayload(e.to_string());
    match col {
        EntityCollection::Papers => papers.push(typed_paper(value, local_raw, for_cloud)?),
        EntityCollection::Notes => notes.push(typed_note(value, local_raw, for_cloud)?),
        EntityCollection::Folders => folders.push(serde_json::from_value(value).map_err(err)?),
        EntityCollection::SavedSearches => {
            saved_searches.push(serde_json::from_value(value).map_err(err)?);
        }
        EntityCollection::TagColorRecords => {
            tag_color_records.push(serde_json::from_value(value).map_err(err)?);
        }
    }
    Ok(())
}
