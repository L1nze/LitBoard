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
        if arrays::is_set_field(field) { merged.insert(field.to_owned(), arrays::merge_set([b, l, r])); return; }
        if arrays::is_id_field(field) {
            merged.insert(field.to_owned(), arrays::merge_items(plan, field, [b, l, r], mode, conflicts));
            return;
        }
        if field == "sourceMeta" && merge_source_meta([b, l, r], merged) { return; }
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

/// 按键三方合并 `sourceMeta`，单调传播内部 `litboard.trashHiddenAt` 避免回收站隐藏标记误报冲突。
fn merge_source_meta([b, l, r]: [Option<&Value>; 3], merged: &mut Map<String, Value>) -> bool {
    let empty = Map::new();
    let (Some(bo), Some(lo), Some(ro)) = (
        b.map_or(Some(&empty), Value::as_object),
        l.map_or(Some(&empty), Value::as_object),
        r.map_or(Some(&empty), Value::as_object),
    ) else { return false };
    let keys: BTreeSet<_> = bo.keys().chain(lo.keys()).chain(ro.keys()).collect();
    let mut out = Map::new();
    for key in keys {
        let (bv, lv, rv) = (bo.get(key), lo.get(key), ro.get(key));
        if key == "litboard.trashHiddenAt"
            && let (Some(a), Some(b)) = (lv.and_then(Value::as_i64), rv.and_then(Value::as_i64))
        {
            out.insert(key.clone(), Value::from(a.max(b)));
            continue;
        }
        if lv == rv { if let Some(v) = lv { out.insert(key.clone(), v.clone()); } }
        else if lv == bv { if let Some(v) = rv { out.insert(key.clone(), v.clone()); } }
        else if rv == bv { if let Some(v) = lv { out.insert(key.clone(), v.clone()); } }
        else { return false; }
    }
    if out.is_empty() && l.is_none() && r.is_none() { merged.remove("sourceMeta"); }
    else { merged.insert("sourceMeta".into(), Value::Object(out)); }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 回收站永久隐藏标记单侧新增时应自动合并，不产生同步冲突。
    #[test]
    fn trash_hidden_source_meta_merges_without_conflict() {
        let plan = EntityPlan {
            collection: EntityCollection::Papers, id: "p1".into(), status: crate::plan_types::EntityStatus::Conflict,
            base: None, local: None, cloud_local: None, cloud_remote: None, merged: None, conflicts: Vec::new(),
        };
        let local = json!({"id":"p1","deletedAt":100,"updatedAt":200,"sourceMeta":{"litboard.trashHiddenAt":100}});
        let remote = json!({"id":"p1","deletedAt":100,"updatedAt":150,"sourceMeta":{}});
        let (merged, conflicts) = merge_fields_three_way(&plan, None, &local, &remote, SyncMode::Sync, 300);
        assert!(conflicts.is_empty());
        assert_eq!(merged["sourceMeta"]["litboard.trashHiddenAt"], json!(100));
        let other = json!({"id":"p1","updatedAt":150,"sourceMeta":{"custom":"b"}});
        let local2 = json!({"id":"p1","updatedAt":200,"sourceMeta":{"custom":"a"}});
        let (_, conflicts2) = merge_fields_three_way(&plan, None, &local2, &other, SyncMode::Sync, 300);
        assert_eq!(conflicts2.len(), 1);
        let base_hidden = json!({"id":"p1","deletedAt":100,"updatedAt":150,"sourceMeta":{"litboard.trashHiddenAt":100}});
        let restored = json!({"id":"p1","deletedAt":null,"updatedAt":220,"sourceMeta":{}});
        let (merged_restored, c3) = merge_fields_three_way(&plan, Some(&base_hidden), &restored, &base_hidden, SyncMode::Sync, 300);
        assert!(c3.is_empty() && merged_restored["sourceMeta"].get("litboard.trashHiddenAt").is_none());
        let bad_a = json!({"id":"p1","updatedAt":200,"sourceMeta":{"litboard.trashHiddenAt":"x"}});
        let bad_b = json!({"id":"p1","updatedAt":200,"sourceMeta":{"litboard.trashHiddenAt":"y"}});
        assert_eq!(merge_fields_three_way(&plan, None, &bad_a, &bad_b, SyncMode::Sync, 300).1.len(), 1);
    }
}
