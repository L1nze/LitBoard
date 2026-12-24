//! 实体字段级三方合并、墓碑传播冲突裁决与时间传播。

#[path = "plan_merge_arrays.rs"]
mod arrays;

pub(crate) use arrays::{apply_item_choice, deduplicate_paper_arrays};
use crate::pins::same_optional_content;
use crate::plan::entity_time;
use crate::plan_types::{ConflictChoice, EntityCollection, EntityPlan, SyncConflict, SyncMode};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// 合并字段及集合，返回默认结果与未决冲突。
pub(crate) fn merge_fields_three_way(
    plan: &EntityPlan,
    base: Option<&Value>,
    local: &Value,
    remote: &Value,
    mode: SyncMode,
    now: i64,
) -> (Value, Vec<SyncConflict>) {
    let empty = Map::new();
    let b_obj = base.and_then(Value::as_object).unwrap_or(&empty);
    let l_obj = local.as_object().unwrap_or(&empty);
    let r_obj = remote.as_object().unwrap_or(&empty);
    let keys: BTreeSet<_> = b_obj.keys().chain(l_obj.keys()).chain(r_obj.keys()).collect();
    let mut merged = l_obj.clone();
    let mut conflicts = Vec::new();
    for field in keys {
        if comparable_field(plan.collection, field) {
            resolve_single_field(plan, field, [b_obj.get(field), l_obj.get(field), r_obj.get(field)],
                mode, &mut merged, &mut conflicts);
        }
    }
    let mut out = Value::Object(merged);
    let synthesized = !same_optional_content(Some(&out), Some(local))
        && !same_optional_content(Some(&out), Some(remote));
    propagate_times(&mut out, base, local, remote, if synthesized { now } else { 0 });
    (out, conflicts)
}

/// 跳过实体时间和主附件兼容字段。
fn comparable_field(collection: EntityCollection, field: &str) -> bool {
    if matches!(field, "updatedAt" | "addedAt" | "lastReadAt") {
        return false;
    }
    collection != EntityCollection::Papers || !matches!(field,
        "pdfFileName" | "pdfPath" | "pdfFingerprint" | "pdfCloudName" | "pdfSyncSignature")
}

/// 裁决集合、标量及墓碑的单字段差异。
fn resolve_single_field(
    plan: &EntityPlan,
    field: &str,
    [b, l, r]: [Option<&Value>; 3],
    mode: SyncMode,
    merged: &mut Map<String, Value>,
    conflicts: &mut Vec<SyncConflict>,
) {
    if plan.collection == EntityCollection::Papers {
        if arrays::is_set_field(field) {
            merged.insert(field.to_owned(), arrays::merge_set([b, l, r]));
            return;
        }
        if arrays::is_id_field(field) {
            merged.insert(field.to_owned(), arrays::merge_items(plan, field, [b, l, r], mode, conflicts));
            return;
        }
    }
    if l == r || (field == "deletedAt" && resolve_tombstone_field(plan, l, r, merged)) {
        return;
    }
    if field != "deletedAt" && l == b {
        if let Some(rv) = r { merged.insert(field.to_owned(), rv.clone()); }
        else { merged.remove(field); }
    } else if field == "deletedAt" || r != b {
        push_field_conflict(plan, field, b, l, r, mode, conflicts);
    }
}

/// 记录字段级冲突。
fn push_field_conflict(
    plan: &EntityPlan,
    field: &str,
    b: Option<&Value>,
    l: Option<&Value>,
    r: Option<&Value>,
    mode: SyncMode,
    conflicts: &mut Vec<SyncConflict>,
) {
    let default_choice = if mode == SyncMode::Restore {
        ConflictChoice::Remote
    } else {
        ConflictChoice::Local
    };
    conflicts.push(SyncConflict {
        conflict_id: format!("{}:{}:{field}", plan.collection.as_str(), plan.id),
        collection: plan.collection,
        entity_id: plan.id.clone(),
        field: Some(field.to_owned()),
        deleted_by: None,
        default_choice,
        base: b.cloned(),
        local: l.cloned(),
        remote: r.cloned(),
    });
}

/// 墓碑不早于对侧更新时直接传播删除。
fn resolve_tombstone_field(
    plan: &EntityPlan,
    l: Option<&Value>,
    r: Option<&Value>,
    merged: &mut Map<String, Value>,
) -> bool {
    let l_del = l.and_then(Value::as_i64);
    let r_del = r.and_then(Value::as_i64);
    let l_upd = plan.cloud_local.as_ref().and_then(|v| v.get("updatedAt")).and_then(Value::as_i64).unwrap_or(0);
    let r_upd = plan.cloud_remote.as_ref().and_then(|v| v.get("updatedAt")).and_then(Value::as_i64).unwrap_or(0);
    match (l_del, r_del) {
        (Some(dt), None) if dt >= r_upd => { merged.insert("deletedAt".into(), Value::from(dt)); true }
        (None, Some(dt)) if dt >= l_upd => { merged.insert("deletedAt".into(), Value::from(dt)); true }
        (Some(a), Some(b)) => { merged.insert("deletedAt".into(), Value::from(a.max(b))); true }
        _ => false,
    }
}

/// 保持更新时间单调并传播最早入库和最近阅读时间。
pub(crate) fn propagate_times(target: &mut Value, base: Option<&Value>, local: &Value, remote: &Value, minimum: i64) {
    let sources = [Some(local), Some(remote), base];
    let max_t = sources.into_iter().flatten().map(entity_time).fold(minimum, i64::max);
    if let Some(obj) = target.as_object_mut() {
        obj.insert("updatedAt".into(), Value::from(max_t));
        if let Some(added) = sources.into_iter().flatten().filter_map(|v| v.get("addedAt").and_then(Value::as_i64)).min() {
            obj.insert("addedAt".into(), Value::from(added));
        }
        if let Some(best) = [local, remote].into_iter().filter_map(|v| v.get("lastReadAt").and_then(Value::as_i64)).max() {
            obj.insert("lastReadAt".into(), Value::from(best));
        }
    }
}
