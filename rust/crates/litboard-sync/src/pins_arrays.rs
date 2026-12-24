//! 保留文献中共同附件的已核验登记和提交后快照更新。

use super::{PinMap, SyncPin, pin_key, same_optional_content};
use crate::envelope::{reproject_primary_pdf, strip_local_paper_fields};
use crate::plan::EntityCollection;
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const ARRAY_FIELDS: [&str; 2] = ["attachments", "pdfAnnotations"];
const REGISTRATION_FIELDS: [&str; 3] = ["cloudName", "cloudHash", "cloudSize"];

/// 共享附件仅继承本轮已核验的云端登记。
pub(crate) fn inherit_verified_paper_assets(
    pins: &mut PinMap,
    workspace: &WorkspaceSnapshot,
    verified: &BTreeSet<String>,
) {
    for paper in &workspace.papers {
        let key = pin_key(EntityCollection::Papers, paper.id.as_str());
        if let Some(pin) = pins.get_mut(&key)
            && let Ok(current) = serde_json::to_value(strip_local_paper_fields(paper))
        {
            inherit_paper(pin, &current, verified);
        }
    }
}

/// 仅更新同归属且两侧原始快照相等的资产。
fn inherit_paper(pin: &mut SyncPin, current: &Value, verified: &BTreeSet<String>) {
    let (Some(local), Some(remote)) = (&pin.local, &mut pin.remote) else { return; };
    if local.get("id") != current.get("id") || remote.get("id") != current.get("id")
        || current.get("deletedAt").is_some_and(|v| !v.is_null())
        || remote.get("deletedAt").is_some_and(|v| !v.is_null())
    {
        return;
    }
    for field in ARRAY_FIELDS {
        inherit_array(local, remote, current, field, verified);
    }
    if let Ok(mut paper) = serde_json::from_value::<PaperSnapshot>(remote.clone()) {
        reproject_primary_pdf(&mut paper);
        if let Ok(value) = serde_json::to_value(paper) {
            *remote = value;
        }
    }
}

/// 按标识索引资产快照，重复标识采用首项。
fn index<'a>(paper: &'a Value, field: &str) -> BTreeMap<String, &'a Value> {
    let mut by_id = BTreeMap::new();
    for item in paper.get(field).and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            by_id.entry(id.to_owned()).or_insert(item);
        }
    }
    by_id
}

/// 只在共同项通过身份与内容核对时更新登记。
fn inherit_array(local: &Value, remote: &mut Value, current: &Value, field: &str, verified: &BTreeSet<String>) {
    let local_items = index(local, field);
    let current_items = index(current, field);
    let Some(remote_items) = remote.get_mut(field).and_then(Value::as_array_mut) else { return; };
    for item in remote_items {
        if field == "pdfAnnotations" && item.get("type").and_then(Value::as_str) != Some("snapshot") {
            continue;
        }
        if let Some(id) = item.get("id").and_then(Value::as_str)
            && let (Some(before), Some(after)) = (local_items.get(id), current_items.get(id))
            && *before == item && verified_registration(before, after, verified)
        {
            copy_fields(item, after, &REGISTRATION_FIELDS);
        }
    }
}

/// 确认核验名称、摘要、字节数与未变资产身份。
fn verified_registration(before: &Value, after: &Value, verified: &BTreeSet<String>) -> bool {
    let Some(name) = after.get("cloudName").and_then(Value::as_str) else { return false; };
    if !verified.contains(name)
        || !after.get("cloudHash").and_then(Value::as_str).is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        || !after.get("cloudSize").and_then(Value::as_i64).is_some_and(|n| n >= 0)
    {
        return false;
    }
    let mut expected = before.clone();
    copy_fields(&mut expected, after, &REGISTRATION_FIELDS);
    expected == *after
}

/// 复制指定字段，保留其余快照内容。
fn copy_fields(target: &mut Value, source: &Value, fields: &[&str]) {
    if let Some(obj) = target.as_object_mut() {
        for &field in fields {
            if let Some(value) = source.get(field) {
                obj.insert(field.to_owned(), value.clone());
            } else {
                obj.remove(field);
            }
        }
    }
}

/// 成功提交后刷新已有文献保留项的数组。
pub(crate) fn refresh_paper_asset_pins(pins: &mut PinMap, local: &WorkspaceSnapshot, cloud: &WorkspaceSnapshot) {
    for (workspace, is_local) in [(local, true), (cloud, false)] {
        for paper in &workspace.papers {
            let key = pin_key(EntityCollection::Papers, paper.id.as_str());
            if let Some(pin) = pins.get_mut(&key) {
                let side = if is_local { &mut pin.local } else { &mut pin.remote };
                if let Some(value) = side && let Ok(current) = serde_json::to_value(strip_local_paper_fields(paper)) {
                    copy_fields(value, &current, &ARRAY_FIELDS);
                    copy_fields(value, &current, &["pdfFileName", "pdfFingerprint", "pdfCloudName"]);
                }
            }
        }
    }
    pins.retain(|key, pin| !key.starts_with("papers:")
        || !same_optional_content(pin.local.as_ref(), pin.remote.as_ref()));
}
