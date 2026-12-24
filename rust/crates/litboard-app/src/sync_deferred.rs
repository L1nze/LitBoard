//! 按远端身份持久化跳过的冲突，保留双侧并支持重新决议。

use crate::state::AppState;
use litboard_sync::{ConflictChoice, EntityPlan, EntityStatus, SyncConflict, SyncError, SyncPin, SyncPlan};
use litboard_sync::pins::{pin_key, pin_matches_entry, set_deferred_field};
use serde::{Deserialize, Serialize};
use litboard_ui::SyncDialogsState;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 暂存原始冲突和最近一次核对的双侧内容。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DeferredEntity {
    pin: SyncPin,
    conflicts: Vec<SyncConflict>,
}

pub(crate) type DeferredMap = BTreeMap<String, DeferredEntity>;
type Choices = BTreeMap<String, ConflictChoice>;

impl AppState {
    /// 冻结本轮决议和账号对应的暂存记录。
    pub(crate) fn prepare_sync_choices(&self, plan: &mut SyncPlan, key: &str) -> Result<(Choices, DeferredMap), String> {
        let skipped = &self.view.sync_dialogs.skipped_ids;
        let choices = self.view.sync_dialogs.conflicts.iter().filter_map(|item| {
            let choice = match item.choice_local {
                Some(true) => ConflictChoice::Local,
                Some(false) => ConflictChoice::Remote,
                None if item.conflict_id != "__litboard_local_empty_reset__" && skipped.contains(&item.conflict_id) => ConflictChoice::Local,
                None => return None,
            };
            Some((item.conflict_id.clone(), choice))
        }).collect();
        let mut pending = load(&self.settings_rt.config_dir, key).map_err(|err| err.to_string())?;
        prepare(plan, &choices, skipped, &mut pending)?;
        Ok((choices, pending))
    }
}

/// 导出完整对照值及本轮决议状态。
pub(crate) fn export_originals(plan: &SyncPlan, dialogs: &SyncDialogsState) -> String {
    let values: BTreeMap<_, _> = plan.conflicts.iter().map(|c| (c.conflict_id.as_str(), c)).collect();
    let rows: Vec<_> = dialogs.conflicts.iter().map(|row| {
        let (local, remote) = values.get(row.conflict_id.as_str()).map_or_else(
            || (json!(row.local_preview), json!(row.remote_preview)),
            |conflict| (json!(conflict.local), json!(conflict.remote)),
        );
        let choice = match row.choice_local {
            Some(true) => "local", Some(false) => "remote",
            None if dialogs.skipped_ids.contains(&row.conflict_id) => "skipped",
            None => "unresolved",
        };
        json!({"conflictId": row.conflict_id, "collection": row.collection, "entityId": row.entity_id,
            "field": row.field, "local": local, "remote": remote, "choice": choice })
    }).collect();
    serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into())
}

/// 按账号与库地址散列隔离暂存文件。
fn path(dir: &Path, key: &str) -> PathBuf {
    dir.join("sync-history").join(format!("deferred-{}.json", litboard_sync::sha256_hex(key.as_bytes())))
}

/// 读取暂存决议，损坏时停止同步。
pub(crate) fn load(dir: &Path, key: &str) -> Result<DeferredMap, SyncError> {
    match std::fs::read(path(dir, key)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| SyncError::InvalidPayload(format!("跳过冲突记录损坏：{e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DeferredMap::new()),
        Err(e) => Err(SyncError::Storage(e.to_string())),
    }
}

/// 更新已核实快照并原子保存仍待处理的冲突。
pub(crate) fn save(dir: &Path, key: &str, mut pending: DeferredMap, pins: &litboard_sync::PinMap) -> Result<usize, String> {
    for (entity, record) in &mut pending {
        if let Some(pin) = pins.get(entity) { record.pin = pin.clone(); }
    }
    let path = path(dir, key);
    if pending.is_empty() && !path.exists() { return Ok(0); }
    let bytes = serde_json::to_vec(&pending).map_err(|e| e.to_string())?;
    litboard_sync::atomic_write_with_bak(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(pending.values().map(|record| record.conflicts.len()).sum())
}

/// 构造双侧保留快照，允许云端缺失。
fn snapshot(entry: &EntityPlan, now: i64) -> SyncPin {
    SyncPin { saved_at: now, local: entry.cloud_local.clone(), remote: entry.cloud_remote.clone() }
}

/// 读取标量或指定标识的列表项。
fn field_value(entity: Option<&Value>, field: Option<&str>) -> Option<Value> {
    let entity = entity?;
    let Some(field) = field else { return Some(entity.clone()); };
    if let Some((name, id)) = field.split_once('#') {
        return entity.get(name)?.as_array()?.iter().find(|item| item.get("id").and_then(Value::as_str) == Some(id)).cloned();
    }
    entity.get(field).cloned()
}

/// 将既有暂存项恢复为当前双侧对照。
fn current_conflict(entry: &EntityPlan, old: &SyncConflict) -> SyncConflict {
    let mut conflict = old.clone();
    if entry.cloud_local.is_none() || entry.cloud_remote.is_none() || entry.merged.is_none() {
        conflict.field = None;
        conflict.conflict_id = format!("{}:{}:entity", entry.collection.as_str(), entry.id);
        conflict.base = entry.base.clone();
    }
    conflict.local = field_value(entry.cloud_local.as_ref(), conflict.field.as_deref());
    conflict.remote = field_value(entry.cloud_remote.as_ref(), conflict.field.as_deref());
    conflict.deleted_by = match (conflict.local.is_none(), conflict.remote.is_none()) {
        (true, false) => Some("local".into()), (false, true) => Some("remote".into()), _ => None,
    };
    conflict
}

/// 自动核对隐藏原状暂存，手动或变化后重新展示。
pub(crate) fn review(plan: &mut SyncPlan, pending: &DeferredMap, manual: bool) {
    if pending.is_empty() { return; }
    restore_absent_entries(plan, pending);
    plan.conflicts.retain(|c| !pending.contains_key(&pin_key(c.collection, &c.entity_id)));
    for entry in &mut plan.entities {
        let key = pin_key(entry.collection, &entry.id);
        let Some(record) = pending.get(&key) else { continue };
        let stable = pin_matches_entry(&record.pin, entry);
        if stable { plan.active_pins.insert(key.clone(), snapshot(entry, record.pin.saved_at)); }
        else { plan.active_pins.remove(&key); }
        if stable && !manual { continue; }
        if stable { entry.conflicts.clear(); }
        for old in &record.conflicts {
            let conflict = current_conflict(entry, old);
            if !entry.conflicts.iter().any(|c| c.conflict_id == conflict.conflict_id) {
                entry.conflicts.push(conflict);
            }
        }
        plan.conflicts.extend(entry.conflicts.iter().cloned());
    }
    plan.requires_resolution = !plan.conflicts.is_empty() || plan.bulk_delete_guard.triggered || plan.review_warning.is_some();
}

/// 两侧均缺失仍可明确处理原来的待办。
fn restore_absent_entries(plan: &mut SyncPlan, pending: &DeferredMap) {
    let present: BTreeSet<_> = plan.entities.iter().map(|e| pin_key(e.collection, &e.id)).collect();
    for (key, record) in pending {
        if !present.contains(key) && let Some(old) = record.conflicts.first() {
            plan.entities.push(EntityPlan {
                collection: old.collection, id: old.entity_id.clone(), status: EntityStatus::Absent,
                base: None, local: None, cloud_local: None, cloud_remote: None, merged: None, conflicts: Vec::new(),
            });
        }
    }
}

/// 处理原状暂存项的明确云端决议。
fn adopt_remote(entry: &mut EntityPlan, conflict: &SyncConflict) {
    if let Some(field) = &conflict.field {
        for value in [&mut entry.local, &mut entry.cloud_local].into_iter().flatten() {
            set_deferred_field(value, field, conflict.remote.clone());
        }
    } else {
        entry.local = entry.cloud_remote.clone();
        entry.cloud_local = entry.cloud_remote.clone();
    }
}

/// 冻结用户决议与尚未完成的暂存项。
pub(crate) fn prepare(plan: &mut SyncPlan, choices: &BTreeMap<String, ConflictChoice>, skipped: &BTreeSet<String>, pending: &mut DeferredMap) -> Result<(), String> {
    for conflict in &plan.conflicts {
        if !choices.contains_key(&conflict.conflict_id) { return Err("仍有未决议的同步冲突".into()); }
    }
    let visible_ids: BTreeSet<_> = plan.conflicts.iter().map(|c| c.conflict_id.as_str()).collect();
    for entry in &mut plan.entities {
        let key = pin_key(entry.collection, &entry.id);
        let visible: Vec<_> = entry.conflicts.iter().filter(|c| visible_ids.contains(c.conflict_id.as_str())).cloned().collect();
        if visible.is_empty() { continue; }
        update_record(pending, &key, entry, &visible, skipped, plan.now);
        if plan.active_pins.contains_key(&key) {
            if entry.cloud_remote.is_none() && !pending.contains_key(&key)
                && visible.iter().any(|c| choices.get(&c.conflict_id) == Some(&ConflictChoice::Local)) {
                plan.active_pins.remove(&key);
            } else {
                apply_stable_choices(entry, &visible, choices, skipped);
                plan.active_pins.insert(key, snapshot(entry, plan.now));
            }
        } else if entry.cloud_remote.is_none() && visible.iter().any(|c| skipped.contains(&c.conflict_id)) {
            plan.active_pins.insert(key, snapshot(entry, plan.now));
        }
    }
    Ok(())
}

/// 保留当前跳过原文并移除已明确决议项。
fn update_record(pending: &mut DeferredMap, key: &str, entry: &EntityPlan, conflicts: &[SyncConflict], skipped: &BTreeSet<String>, now: i64) {
    if let Some(record) = pending.get_mut(key) {
        record.conflicts.retain(|old| !conflicts.iter().any(|c| c.field.is_none() || c.conflict_id == old.conflict_id));
        if record.conflicts.is_empty() { pending.remove(key); }
    }
    for conflict in conflicts.iter().filter(|c| skipped.contains(&c.conflict_id)) {
        let record = pending.entry(key.to_owned()).or_insert_with(|| DeferredEntity {
            pin: snapshot(entry, now), conflicts: Vec::new(),
        });
        record.conflicts.push(conflict.clone());
    }
}

/// 原状暂存只修改用户明确选择的字段。
fn apply_stable_choices(entry: &mut EntityPlan, conflicts: &[SyncConflict], choices: &BTreeMap<String, ConflictChoice>, skipped: &BTreeSet<String>) {
    for conflict in conflicts {
        if !skipped.contains(&conflict.conflict_id) && choices.get(&conflict.conflict_id) == Some(&ConflictChoice::Remote) {
            adopt_remote(entry, conflict);
        }
    }
}
