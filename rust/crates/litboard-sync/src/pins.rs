//! 本机保留登记（pins）：维持「本机保留、云端不覆盖」分叉并在任意一侧变更时自动解除。

#[path = "pins_arrays.rs"]
mod arrays;
pub(crate) use arrays::{inherit_verified_paper_assets, refresh_paper_asset_pins};

use crate::envelope::{rebuild_tag_colors, strip_local_note_fields, strip_local_paper_fields};
use crate::plan::{EntityCollection, EntityPlan};
use litboard_protocol::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 单个实体的本机保留分叉登记。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPin {
    /// 登记保存时间戳（毫秒）。
    pub saved_at: i64,
    /// 本机侧云端形态快照（不存在时为 `None`）。
    pub local: Option<Value>,
    /// 云端侧快照（必须存在，否则不登记分叉）。
    pub remote: Option<Value>,
}

/// 实体键到分叉登记的映射（键格式：`"<collection>:<id>"`）。
pub type PinMap = BTreeMap<String, SyncPin>;

/// 构造登记键。
pub fn pin_key(collection: EntityCollection, id: &str) -> String {
    format!("{}:{id}", collection.as_str())
}

/// 比较实体时忽略时间、附件投影及集合顺序。
pub(crate) fn comparable_content(value: &Value) -> Value {
    let mut cloned = value.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.remove("updatedAt");
        obj.remove("addedAt");
        obj.remove("lastReadAt");
        obj.remove("pdfFileName");
        obj.remove("pdfPath");
        obj.remove("pdfFingerprint");
        obj.remove("pdfCloudName");
        obj.remove("pdfSyncSignature");
        for field in ["tags", "folderIds", "relatedIds", "researchIds"] {
            if let Some(items) = obj.get_mut(field).and_then(Value::as_array_mut) {
                items.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                items.dedup();
            }
        }
    }
    cloned
}

/// 判断两个可选实体快照在忽略时间戳后是否等价。
pub(crate) fn same_optional_content(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => comparable_content(a) == comparable_content(b),
        _ => false,
    }
}

/// 将单集合转为 `id -> 云端形态 Value` 映射。
fn collection_cloud_values(
    workspace: &WorkspaceSnapshot,
    collection: EntityCollection,
) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    match collection {
        EntityCollection::Papers => {
            for p in &workspace.papers {
                let cloud = strip_local_paper_fields(p);
                if let Ok(v) = serde_json::to_value(cloud) {
                    map.insert(p.id.as_str().to_owned(), v);
                }
            }
        }
        EntityCollection::Notes => {
            for n in &workspace.notes {
                let cloud = strip_local_note_fields(n);
                if let Ok(v) = serde_json::to_value(cloud) {
                    map.insert(n.id.clone(), v);
                }
            }
        }
        EntityCollection::Folders => insert_serialized(&workspace.folders, |f| &f.id, &mut map),
        EntityCollection::SavedSearches => {
            insert_serialized(&workspace.saved_searches, |s| &s.id, &mut map);
        }
        EntityCollection::TagColorRecords => {
            insert_serialized(&workspace.tag_color_records, |t| &t.tag, &mut map);
        }
    }
    map
}

/// 序列化同质实体列表写入映射表。
fn insert_serialized<T: Serialize>(
    items: &[T],
    key_of: impl Fn(&T) -> &str,
    map: &mut BTreeMap<String, Value>,
) {
    for item in items {
        if let Ok(v) = serde_json::to_value(item) {
            map.insert(key_of(item).to_owned(), v);
        }
    }
}

/// 从本机工作区与云端保留工作区的差异中提取本机保留登记。
pub fn extract_workspace_pins(
    local_workspace: &WorkspaceSnapshot,
    cloud_workspace: &WorkspaceSnapshot,
    now: i64,
) -> PinMap {
    let mut pins = PinMap::new();
    for collection in EntityCollection::ALL {
        let local_map = collection_cloud_values(local_workspace, collection);
        let cloud_map = collection_cloud_values(cloud_workspace, collection);
        for (id, local_val) in &local_map {
            let Some(remote_val) = cloud_map.get(id) else {
                continue;
            };
            if same_optional_content(Some(local_val), Some(remote_val)) {
                continue;
            }
            pins.insert(
                pin_key(collection, id),
                SyncPin {
                    saved_at: now,
                    local: Some(local_val.clone()),
                    remote: Some(remote_val.clone()),
                },
            );
        }
        for (id, remote_val) in &cloud_map {
            if !local_map.contains_key(id) {
                pins.insert(
                    pin_key(collection, id),
                    SyncPin { saved_at: now, local: None, remote: Some(remote_val.clone()) },
                );
            }
        }
    }
    pins
}

/// 合并登记表，同名键由新登记覆盖旧登记。
pub fn merge_pin_maps(base_pins: &PinMap, new_pins: &PinMap) -> PinMap {
    let mut merged = base_pins.clone();
    for (k, v) in new_pins {
        merged.insert(k.clone(), v.clone());
    }
    merged
}

/// 判断暂存实体的两侧内容是否仍一致。
pub fn pin_matches_entry(pin: &SyncPin, entry: &EntityPlan) -> bool {
    same_optional_content(pin.local.as_ref(), entry.cloud_local.as_ref())
        && same_optional_content(pin.remote.as_ref(), entry.cloud_remote.as_ref())
}

/// 在暂存实体中应用单字段或对象决议。
pub fn set_deferred_field(target: &mut Value, field: &str, value: Option<Value>) {
    if let Some((name, _)) = field.split_once('#').filter(|(name, _)| matches!(*name, "attachments" | "pdfAnnotations"))
        && value.is_some() && !target.get(name).is_some_and(Value::is_array)
        && let Some(obj) = target.as_object_mut() {
        obj.insert(name.to_owned(), Value::Array(Vec::new()));
    }
    if crate::plan_merge::apply_item_choice(target, field, value.clone()) { return; }
    if let Some(obj) = target.as_object_mut() {
        if let Some(v) = value { obj.insert(field.to_owned(), v); } else { obj.remove(field); }
    }
}

/// 评估既有登记是否继续有效：仅当双侧快照仍与登记一致时保留。
pub fn evaluate_sync_pins(pins: &PinMap, entities: &[EntityPlan]) -> PinMap {
    let mut active = PinMap::new();
    for (key, pin) in pins {
        if pin.local.is_some() && pin.remote.is_none() {
            continue;
        }
        let Some(entry) = entities.iter().find(|e| pin_key(e.collection, &e.id) == *key) else {
            continue;
        };
        if pin_matches_entry(pin, entry) {
            active.insert(key.clone(), pin.clone());
        }
    }
    active
}

/// 按有效登记调整待上传工作区，将被登记实体替换为远端快照或补回远端记录。
pub fn apply_pins_to_workspace(workspace: &WorkspaceSnapshot, pins: &PinMap) -> WorkspaceSnapshot {
    if pins.is_empty() {
        return workspace.clone();
    }
    let papers = apply_pins_to_vec(&workspace.papers, EntityCollection::Papers, |p| p.id.as_str(), pins);
    let notes = apply_pins_to_vec(&workspace.notes, EntityCollection::Notes, |n| n.id.as_str(), pins);
    let folders = apply_pins_to_vec(&workspace.folders, EntityCollection::Folders, |f| f.id.as_str(), pins);
    let saved_searches = apply_pins_to_vec(
        &workspace.saved_searches,
        EntityCollection::SavedSearches,
        |s| s.id.as_str(),
        pins,
    );
    let tag_color_records = apply_pins_to_vec(
        &workspace.tag_color_records,
        EntityCollection::TagColorRecords,
        |t| t.tag.as_str(),
        pins,
    );
    let tag_colors = rebuild_tag_colors(&tag_color_records, &workspace.tag_colors);
    WorkspaceSnapshot { papers, notes, folders, saved_searches, tag_colors, tag_color_records }
}

/// 对单个集合应用登记表替换与补插。
fn apply_pins_to_vec<T>(
    items: &[T],
    collection: EntityCollection,
    key_of: impl Fn(&T) -> &str,
    pins: &PinMap,
) -> Vec<T>
where
    T: Clone + for<'de> Deserialize<'de>,
{
    let prefix = format!("{}:", collection.as_str());
    let mut present = BTreeMap::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = key_of(item);
        if let Some(pin) = pins.get(&pin_key(collection, id)) {
            if let Some(val) = &pin.remote
                && let Ok(remote_item) = serde_json::from_value::<T>(val.clone())
            {
                present.insert(id.to_owned(), true);
                out.push(remote_item);
            }
            continue;
        }
        present.insert(id.to_owned(), true);
        out.push(item.clone());
    }
    for (k, pin) in pins {
        if let Some(id) = k.strip_prefix(&prefix)
            && !present.contains_key(id)
            && let Some(val) = &pin.remote
            && let Ok(remote_item) = serde_json::from_value::<T>(val.clone())
        {
            out.push(remote_item);
        }
    }
    out
}

/// 类型断言辅助，确保五类实体均可按泛型反序列化。
#[allow(dead_code)]
fn _assert_pin_entities() {
    fn check<T: for<'de> Deserialize<'de>>() {}
    check::<PaperSnapshot>();
    check::<NoteSnapshot>();
    check::<FolderSnapshot>();
    check::<SavedSearchSnapshot>();
    check::<TagColorRecordSnapshot>();
}
