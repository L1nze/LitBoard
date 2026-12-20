//! 实体字段级三方合并、墓碑传播冲突裁决与 `lastReadAt` 传播。

use crate::plan::entity_time;
use crate::plan_types::{ConflictChoice, EntityPlan, SyncConflict, SyncMode};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// 字段级三方合并：忽略时间戳冲突，单侧修改自动采纳，双侧修改或旧墓碑冲突产出字段冲突。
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
    let mut keys = BTreeSet::new();
    keys.extend(b_obj.keys().chain(l_obj.keys()).chain(r_obj.keys()).cloned());
    let mut merged = l_obj.clone();
    let mut conflicts = Vec::new();
    for field in keys {
        if !matches!(field.as_str(), "updatedAt" | "addedAt" | "lastReadAt") {
            resolve_single_field(
                plan,
                &field,
                b_obj.get(&field),
                l_obj.get(&field),
                r_obj.get(&field),
                mode,
                &mut merged,
                &mut conflicts,
            );
        }
    }
    let mut out = Value::Object(merged);
    let max_t = entity_time(local).max(entity_time(remote)).max(now);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("updatedAt".into(), Value::from(max_t));
    }
    propagate_last_read_at(&mut out, local, remote);
    (out, conflicts)
}

/// 裁决单个字段并按需记录冲突（墓碑 `deletedAt` 优先按时间戳传播；旧删除与较新编辑产生冲突）。
#[allow(clippy::too_many_arguments)]
fn resolve_single_field(
    plan: &EntityPlan,
    field: &str,
    b: Option<&Value>,
    l: Option<&Value>,
    r: Option<&Value>,
    mode: SyncMode,
    merged: &mut Map<String, Value>,
    conflicts: &mut Vec<SyncConflict>,
) {
    if l == r {
        return;
    }
    if field == "deletedAt" {
        if resolve_tombstone_field(plan, l, r, merged) {
            return;
        }
        push_field_conflict(plan, field, b, l, r, mode, conflicts);
        return;
    }
    if l == b {
        if let Some(rv) = r {
            merged.insert(field.to_owned(), rv.clone());
        } else {
            merged.remove(field);
        }
    } else if r != b {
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

/// 墓碑传播：`deletedAt >= 对方 updatedAt` 时直接传播删除。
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

/// 传播 `lastReadAt`（取双侧较大值，不产生内容冲突）。
pub(crate) fn propagate_last_read_at(target: &mut Value, local: &Value, remote: &Value) {
    let l = local.get("lastReadAt").and_then(Value::as_i64);
    let r = remote.get("lastReadAt").and_then(Value::as_i64);
    if let Some(best) = l.into_iter().chain(r).max()
        && let Some(obj) = target.as_object_mut()
    {
        obj.insert("lastReadAt".into(), Value::from(best));
    }
}
