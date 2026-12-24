//! 文献集合字段的三方合并与逐项决议。

use crate::plan_types::{ConflictChoice, EntityPlan, SyncConflict, SyncMode};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// 判断是否属于文献的基础类型集合。
pub(super) fn is_set_field(field: &str) -> bool {
    matches!(field, "tags" | "folderIds" | "relatedIds" | "researchIds")
}

/// 判断是否属于按标识合并的对象列表。
pub(super) fn is_id_field(field: &str) -> bool {
    matches!(field, "attachments" | "pdfAnnotations")
}

/// 提取数组元素，缺失字段视为空集合。
fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// 采用独立新增项并传播任意单侧删除。
pub(super) fn merge_set(sides: [Option<&Value>; 3]) -> Value {
    let [base, local, remote] = sides.map(array);
    let base_keys: HashSet<_> = base.iter().filter_map(Value::as_str).collect();
    let remote_keys: HashSet<_> = remote.iter().filter_map(Value::as_str).collect();
    let mut seen = HashSet::new();
    let local = local.iter().filter(|v| {
        v.as_str().is_some_and(|k| !base_keys.contains(k) || remote_keys.contains(k))
    });
    let remote = remote.iter().filter(|v| v.as_str().is_some_and(|k| !base_keys.contains(k)));
    Value::Array(local.chain(remote).filter(|v| seen.insert(v.as_str())).cloned().collect())
}

/// 提取对象的标识。
fn item_id(item: &Value) -> Option<&str> {
    item.get("id").and_then(Value::as_str)
}

/// 按标识索引对象并保留首个同标识项。
fn index(items: &[Value]) -> HashMap<&str, &Value> {
    let mut by_id = HashMap::new();
    for item in items {
        if let Some(id) = item_id(item) {
            by_id.entry(id).or_insert(item);
        }
    }
    by_id
}

/// 按标识合并对象，独立变更互不影响。
pub(super) fn merge_items(
    plan: &EntityPlan,
    field: &str,
    sides: [Option<&Value>; 3],
    mode: SyncMode,
    conflicts: &mut Vec<SyncConflict>,
) -> Value {
    let [base, local, remote] = sides.map(array);
    let [b, l, r] = [base, local, remote].map(index);
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    let order = if local == base || (l == r && remote != base) {
        [remote, local]
    } else {
        [local, remote]
    };
    for id in order.into_iter().flatten().filter_map(item_id).filter(|id| seen.insert(*id)) {
        let sides = [b.get(id).copied(), l.get(id).copied(), r.get(id).copied()];
        if let Some(item) = resolve_item(plan, field, id, sides, mode, conflicts) {
            merged.push(item.clone());
        }
    }
    Value::Array(merged)
}

/// 对同一标识的分歧或删除编辑冲突逐项裁决。
fn resolve_item<'a>(
    plan: &EntityPlan,
    field: &str,
    id: &str,
    [base, local, remote]: [Option<&'a Value>; 3],
    mode: SyncMode,
    conflicts: &mut Vec<SyncConflict>,
) -> Option<&'a Value> {
    if local == base {
        return remote;
    }
    if remote == base || local == remote {
        return local;
    }
    let field = format!("{field}#{id}");
    let deleted_by = if local.is_none() { Some("local") } else if remote.is_none() { Some("remote") } else { None };
    let default_choice = if mode == SyncMode::Restore && local.is_some() {
        ConflictChoice::Remote
    } else {
        ConflictChoice::Local
    };
    conflicts.push(SyncConflict {
        conflict_id: format!("{}:{}:{field}", plan.collection.as_str(), plan.id),
        collection: plan.collection, entity_id: plan.id.clone(), field: Some(field),
        deleted_by: deleted_by.map(str::to_owned), default_choice,
        base: base.cloned(), local: local.cloned(), remote: remote.cloned(),
    });
    local
}

/// 将单个对象的选定值写回数组。
pub(crate) fn apply_item_choice(target: &mut Value, field: &str, picked: Option<Value>) -> bool {
    let Some((name, id)) = field.split_once('#').filter(|(name, _)| is_id_field(name)) else {
        return false;
    };
    if let Some(items) = target.get_mut(name).and_then(Value::as_array_mut) {
        let position = items.iter().position(|item| item_id(item) == Some(id));
        match (position, picked) {
            (Some(i), Some(item)) => items[i] = item,
            (Some(i), None) => { items.remove(i); }
            (None, Some(item)) => items.push(item),
            (None, None) => {},
        }
    }
    true
}

/// 统一去重，避免数据库主键冲突。
pub(crate) fn deduplicate_paper_arrays(paper: &mut Value) {
    for field in ["tags", "folderIds", "relatedIds", "researchIds", "attachments", "pdfAnnotations"] {
        if let Some(items) = paper.get_mut(field).and_then(Value::as_array_mut) {
            let mut seen = HashSet::new();
            items.retain(|v| {
                let key = if is_id_field(field) { item_id(v) } else { v.as_str() };
                key.is_none_or(|key| seen.insert(key.to_owned()))
            });
        }
    }
}
