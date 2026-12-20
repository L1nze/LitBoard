//! 实体内容签名、SHA-1 哈希与增量保存三方冲突裁决（对齐 `js/model.js` 与 `electron/db.js`）。

use litboard_model::WorkspaceSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;

/// 工作区各集合的实体签名表（用于 `baseSignatures` 增量保存与冲突检测）。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSignatures {
    /// 文献 ID → 内容签名。
    pub papers: BTreeMap<String, String>,
    /// 笔记 ID → 内容签名。
    pub notes: BTreeMap<String, String>,
    /// 目录 ID → 内容签名。
    pub folders: BTreeMap<String, String>,
    /// 智能检索 ID → 内容签名。
    pub saved_searches: BTreeMap<String, String>,
    /// 标签名 → 内容签名。
    pub tag_color_records: BTreeMap<String, String>,
}

/// 单实体增量保存裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveVerdict {
    /// 写入本次变更。
    Write,
    /// 本地未改或与库内已一致，跳过写入。
    Skip,
    /// 本地与库内相对基线均发生不同修改，报告冲突。
    Conflict,
}

/// 递归对 JSON 对象键排序以产出确定性规范值。
pub fn stable_value(value: Value) -> Value {
    match value {
        Value::Array(arr) => Value::Array(arr.into_iter().map(stable_value).collect()),
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.into_iter().map(|(k, v)| (k, stable_value(v))).collect();
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// 生成剔除 `updatedAt` / `addedAt` / `lastReadAt` 的稳定内容签名串。
pub fn entity_signature<T: Serialize>(entity: &T) -> String {
    let mut val = serde_json::to_value(entity).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.remove("updatedAt");
        obj.remove("addedAt");
        obj.remove("lastReadAt");
    }
    serde_json::to_string(&stable_value(val)).unwrap_or_default()
}

/// 计算与 `electron/db.js::hashEntity` 同口径的 SHA-1 十六进制哈希。
pub fn entity_sha1_hash<T: Serialize>(entity: &T) -> String {
    let sig = entity_signature(entity);
    let digest = Sha1::digest(sig.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// 计算整个工作区各集合的实体签名映射。
pub fn workspace_signatures(ws: &WorkspaceSnapshot) -> WorkspaceSignatures {
    WorkspaceSignatures {
        papers: ws.papers.iter().map(|p| (p.id.as_str().to_owned(), entity_signature(p))).collect(),
        notes: ws.notes.iter().map(|n| (n.id.clone(), entity_signature(n))).collect(),
        folders: ws.folders.iter().map(|f| (f.id.clone(), entity_signature(f))).collect(),
        saved_searches: ws.saved_searches.iter().map(|s| (s.id.clone(), entity_signature(s))).collect(),
        tag_color_records: ws.tag_color_records.iter().map(|r| (r.tag.clone(), entity_signature(r))).collect(),
    }
}

/// 执行与 `electron/db.js::saveState` 完全一致的五分支增量保存裁决。
pub fn decide_entity_save(base_sig: Option<&str>, db_sig: Option<&str>, incoming_sig: &str) -> SaveVerdict {
    let Some(base) = base_sig else {
        return if db_sig != Some(incoming_sig) { SaveVerdict::Write } else { SaveVerdict::Skip };
    };
    if incoming_sig == base {
        return SaveVerdict::Skip;
    }
    let Some(current) = db_sig else {
        return SaveVerdict::Write;
    };
    if current == base {
        SaveVerdict::Write
    } else if current == incoming_sig {
        SaveVerdict::Skip
    } else {
        SaveVerdict::Conflict
    }
}
