//! 阶段 0 JSON 字段级对拍工具，支持整数/浮点数值等价比较与路径定位。

use serde_json::{Map, Value};
use std::collections::HashMap;

/// 判断两个 JSON 数值在语义上是否相等（如 `10` 与 `10.0`）。
fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if a == b {
        return true;
    }
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() == 0.0,
        _ => false,
    }
}

/// 递归比对两个 JSON 值，发现首个差异即返回精确字段路径。
pub fn diff_json(actual: &Value, expected: &Value, path: &str) -> Option<String> {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) if numbers_equal(a, b) => None,
        (Value::Array(a), Value::Array(b)) => diff_array(a, b, path),
        (Value::Object(a), Value::Object(b)) => diff_object(a, b, path),
        _ if actual == expected => None,
        _ => Some(format!("{path}: actual={actual}, expected={expected}")),
    }
}

/// 逐元素比对两个 JSON 数组。
fn diff_array(a: &[Value], b: &[Value], path: &str) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{path}.length: actual={}, expected={}", a.len(), b.len()));
    }
    for (idx, (left, right)) in a.iter().zip(b.iter()).enumerate() {
        if let Some(mismatch) = diff_json(left, right, &format!("{path}[{idx}]")) {
            return Some(mismatch);
        }
    }
    None
}

/// 逐键比对两个 JSON 对象，确保键集合完全一致。
fn diff_object(a: &Map<String, Value>, b: &Map<String, Value>, path: &str) -> Option<String> {
    for key in a.keys() {
        if !b.contains_key(key) {
            return Some(format!("{path}.{key}: unexpected key in actual"));
        }
    }
    for (key, expected_val) in b {
        match a.get(key) {
            None => return Some(format!("{path}.{key}: missing key in actual")),
            Some(actual_val) => {
                if let Some(mismatch) = diff_json(actual_val, expected_val, &format!("{path}.{key}")) {
                    return Some(mismatch);
                }
            }
        }
    }
    None
}

/// 按与 JS `stabilizeV1Snapshot` 相同口径归一化 v1 迁移产生的动态字段。
pub fn stabilize_v1_value(mut value: Value) -> Value {
    if let Some(papers) = value.get_mut("papers").and_then(Value::as_array_mut) {
        for paper in papers {
            stabilize_v1_paper(paper);
        }
    }
    for key in ["savedSearches", "tagColorRecords"] {
        if let Some(items) = value.get_mut(key).and_then(Value::as_array_mut) {
            for item in items {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("updatedAt".into(), Value::String("<migrated-now>".into()));
                }
            }
        }
    }
    value
}

/// 归一化单篇 v1 文献生成的附件 ID 及其批注引用。
fn stabilize_v1_paper(paper: &mut Value) {
    let mut id_map = HashMap::new();
    if let Some(atts) = paper.get_mut("attachments").and_then(Value::as_array_mut) {
        for (idx, att) in atts.iter_mut().enumerate() {
            if let Some(old_id) = att.get("id").and_then(Value::as_str).map(str::to_owned) {
                let stable = format!("att_migrated_{}", idx + 1);
                id_map.insert(old_id, stable.clone());
                att["id"] = Value::String(stable);
            }
        }
    }
    if let Some(anns) = paper.get_mut("pdfAnnotations").and_then(Value::as_array_mut) {
        for ann in anns {
            if let Some(old) = ann.get("attachmentId").and_then(Value::as_str)
                && let Some(mapped) = id_map.get(old)
            {
                ann["attachmentId"] = Value::String(mapped.clone());
            }
        }
    }
}
