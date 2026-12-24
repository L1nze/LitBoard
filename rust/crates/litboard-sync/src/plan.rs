//! 实体级三方合并计划生成：LWW、墓碑传播、冲突检测、批量删除保护与 pins 评估。

use crate::envelope::{SYNC_VERSION, strip_local_note_fields, strip_local_paper_fields};
use crate::pins::{evaluate_sync_pins, pin_key, same_optional_content};
use crate::plan_merge::{merge_fields_three_way, propagate_times};
pub use crate::plan_types::{
    BulkDeleteGuard, ConflictChoice, EntityCollection, EntityPlan, EntityStatus, SyncConflict,
    SyncMode, SyncPlan, SyncPlanInput,
};
use litboard_protocol::WorkspaceSnapshot;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// 比较时间戳：取 `max(updatedAt, deletedAt)`，供 LWW 与墓碑传播判定。
pub(crate) fn entity_time(val: &Value) -> i64 {
    let upd = val.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    let del = val.get("deletedAt").and_then(Value::as_i64).unwrap_or(0);
    upd.max(del)
}

/// 将单侧工作区的指定集合转换为 `id -> (原始 Value, 云端形态 Value)` 映射。
fn extract_collection(
    ws: &WorkspaceSnapshot,
    col: EntityCollection,
) -> BTreeMap<String, (Value, Value)> {
    let mut out = BTreeMap::new();
    match col {
        EntityCollection::Papers => {
            for p in &ws.papers {
                let raw = serde_json::to_value(p).unwrap_or(Value::Null);
                let cloud = serde_json::to_value(strip_local_paper_fields(p)).unwrap_or(Value::Null);
                out.insert(p.id.as_str().to_owned(), (raw, cloud));
            }
        }
        EntityCollection::Notes => {
            for n in &ws.notes {
                let raw = serde_json::to_value(n).unwrap_or(Value::Null);
                let cloud = serde_json::to_value(strip_local_note_fields(n)).unwrap_or(Value::Null);
                out.insert(n.id.clone(), (raw, cloud));
            }
        }
        EntityCollection::Folders => collect_plain(&ws.folders, |f| &f.id, &mut out),
        EntityCollection::SavedSearches => collect_plain(&ws.saved_searches, |s| &s.id, &mut out),
        EntityCollection::TagColorRecords => {
            collect_plain(&ws.tag_color_records, |t| &t.tag, &mut out);
        }
    }
    out
}

/// 收集无本机路径字段的普通集合。
fn collect_plain<T: Serialize>(
    list: &[T],
    key_of: impl Fn(&T) -> &str,
    out: &mut BTreeMap<String, (Value, Value)>,
) {
    for item in list {
        let val = serde_json::to_value(item).unwrap_or(Value::Null);
        out.insert(key_of(item).to_owned(), (val.clone(), val));
    }
}

/// 根据同步输入生成完整只读三方合并计划。
pub fn create_sync_plan(input: &SyncPlanInput) -> SyncPlan {
    let mut entities = Vec::new();
    for col in EntityCollection::ALL {
        let base_map = input.base.as_ref().map(|b| extract_collection(b, col)).unwrap_or_default();
        let local_map = extract_collection(&input.local, col);
        let remote_map = extract_collection(&input.remote, col);
        let mut ids = BTreeSet::new();
        ids.extend(base_map.keys().cloned());
        ids.extend(local_map.keys().cloned());
        ids.extend(remote_map.keys().cloned());
        for id in ids {
            let entry = plan_single_entity(
                col,
                &id,
                base_map.get(&id).map(|(_, c)| c.clone()),
                local_map.get(&id).cloned(),
                remote_map.get(&id).map(|(_, c)| c.clone()),
                input.mode,
                input.now,
            );
            if entry.status != EntityStatus::Absent {
                entities.push(entry);
            }
        }
    }
    finalize_plan(input, entities)
}

/// 汇总冲突、评估 pins 与批量删除保护。
fn finalize_plan(input: &SyncPlanInput, entities: Vec<EntityPlan>) -> SyncPlan {
    let active_pins = evaluate_sync_pins(&input.pins, &entities);
    let mut conflicts = Vec::new();
    for entry in &entities {
        let key = pin_key(entry.collection, &entry.id);
        if !active_pins.contains_key(&key) {
            conflicts.extend(entry.conflicts.iter().cloned());
        }
    }
    let bulk_delete_guard = compute_bulk_delete_guard(&input.remote, &entities);
    let requires_resolution = !conflicts.is_empty() || bulk_delete_guard.triggered;
    SyncPlan {
        review_warning: None,
        version: SYNC_VERSION,
        mode: input.mode,
        now: input.now,
        remote_etag: input.remote_etag.clone(),
        remote_hash: crate::envelope::workspace_content_hash(&input.remote),
        entities,
        conflicts,
        bulk_delete_guard,
        active_pins,
        requires_resolution,
    }
}

/// 计算批量删除安全保护阈值（`removed >= max(3, ceil(remote * 10%))`）。
fn compute_bulk_delete_guard(remote: &WorkspaceSnapshot, entities: &[EntityPlan]) -> BulkDeleteGuard {
    let remote_active = remote.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    let mut merged_active = 0;
    let mut removed = 0;
    let active = |value: &Value| value.get("deletedAt").is_none_or(Value::is_null);
    for entry in entities.iter().filter(|e| e.collection == EntityCollection::Papers) {
        if entry.merged.as_ref().is_some_and(active) {
            merged_active += 1;
        } else if entry.cloud_remote.as_ref().is_some_and(active) {
            removed += 1;
        }
    }
    let threshold = 3usize.max(remote_active.div_ceil(10));
    BulkDeleteGuard {
        triggered: remote_active > 0 && removed >= threshold,
        remote_active_count: remote_active,
        merged_active_count: merged_active,
        removed_count: removed,
        threshold,
    }
}

/// 对单个实体执行三方合并与墓碑判定。
fn plan_single_entity(
    col: EntityCollection,
    id: &str,
    base: Option<Value>,
    local_pair: Option<(Value, Value)>,
    remote: Option<Value>,
    mode: SyncMode,
    now: i64,
) -> EntityPlan {
    let (local_raw, local_cloud) = local_pair.unzip();
    let plan = EntityPlan {
        collection: col, id: id.to_owned(), status: EntityStatus::Absent,
        base: base.clone(), local: local_raw, cloud_local: local_cloud.clone(),
        cloud_remote: remote.clone(), merged: None, conflicts: Vec::new(),
    };
    match (local_cloud.as_ref(), remote.as_ref()) {
        (None, None) => plan,
        (None, Some(r)) => plan_missing_local(plan, base.as_ref(), r, mode),
        (Some(l), None) => plan_missing_remote(plan, base.as_ref(), l, mode),
        (Some(l), Some(r)) => plan_both_present(plan, base.as_ref(), l, r, mode, now),
    }
}

/// 处理仅远端存在或本机缺失（删除）场景。
fn plan_missing_local(mut plan: EntityPlan, base: Option<&Value>, remote: &Value, mode: SyncMode) -> EntityPlan {
    if base.is_none() || same_optional_content(Some(remote), base) {
        plan.status = if base.is_some() { EntityStatus::DeletedLocal } else { EntityStatus::RemoteOnly };
        plan.merged = if base.is_some() && mode != SyncMode::Restore { None } else { Some(remote.clone()) };
        return plan;
    }
    plan.status = EntityStatus::DeletedLocalConflict;
    plan.conflicts.push(make_entity_conflict(&plan, Some("local"), ConflictChoice::Local));
    plan
}

/// 处理仅本机存在或远端缺失（删除）场景。
fn plan_missing_remote(mut plan: EntityPlan, base: Option<&Value>, local: &Value, mode: SyncMode) -> EntityPlan {
    if base.is_none() || same_optional_content(Some(local), base) {
        plan.status = if base.is_some() { EntityStatus::DeletedRemote } else { EntityStatus::LocalOnly };
        plan.merged = if base.is_some() { None } else { plan.local.clone() };
        if mode == SyncMode::Restore && base.is_none() {
            plan.conflicts.push(make_entity_conflict(&plan, Some("remote"), ConflictChoice::Local));
        }
        return plan;
    }
    plan.status = EntityStatus::DeletedRemoteConflict;
    let choice = if mode == SyncMode::Restore { ConflictChoice::Remote } else { ConflictChoice::Local };
    plan.merged = plan.local.clone();
    plan.conflicts.push(make_entity_conflict(&plan, Some("remote"), choice));
    plan
}

/// 处理双侧均存在的三方字段合并与墓碑/LWW 判定。
fn plan_both_present(
    mut plan: EntityPlan,
    base: Option<&Value>,
    local: &Value,
    remote: &Value,
    mode: SyncMode,
    now: i64,
) -> EntityPlan {
    if same_optional_content(Some(local), Some(remote)) {
        plan.status = EntityStatus::Unchanged;
        let mut merged = remote.clone();
        propagate_times(&mut merged, base, local, remote, 0);
        plan.merged = Some(merged);
        return plan;
    }
    let (merged, conflicts) = merge_fields_three_way(&plan, base, local, remote, mode, now);
    plan.status = if conflicts.is_empty() { EntityStatus::Merged } else { EntityStatus::Conflict };
    plan.merged = Some(merged);
    plan.conflicts = conflicts;
    plan
}

/// 构造实体级冲突记录。
fn make_entity_conflict(plan: &EntityPlan, deleted_by: Option<&str>, default_choice: ConflictChoice) -> SyncConflict {
    SyncConflict {
        conflict_id: format!("{}:{}:entity", plan.collection.as_str(), plan.id),
        collection: plan.collection, entity_id: plan.id.clone(), field: None,
        deleted_by: deleted_by.map(str::to_owned), default_choice,
        base: plan.base.clone(), local: plan.cloud_local.clone(), remote: plan.cloud_remote.clone(),
    }
}
