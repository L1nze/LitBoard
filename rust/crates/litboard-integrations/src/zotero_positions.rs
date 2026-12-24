//! Zotero 批注位置、类型与截图原始路径解析。
use super::*;
use serde_json::Value;

/// 解析真实物理页码、矩形和墨迹。
pub(super) fn parse_position(ann: &mut ZoteroRawAnnotation) -> bool {
    if ann.position.is_empty() { return true; }
    let Ok(value) = serde_json::from_str::<Value>(&ann.position) else { return false };
    let Some(page) = value["pageIndex"].as_i64().filter(|p| *p >= 0) else { return false };
    ann.page_index = Some(page);
    let rects = serde_json::from_value::<Vec<[f64; 4]>>(value["rects"].clone());
    if let Ok(rects) = rects { ann.rects = rects.into_iter().filter(|r| r[0] <= r[2] && r[1] <= r[3]).collect(); }
    let mut paths_valid = true;
    if let Some(paths) = value["paths"].as_array() {
        let mut points = Vec::new();
        for path in paths {
            let stroke = path_points(path);
            paths_valid &= !stroke.is_empty();
            points.extend(stroke);
        }
        if !points.is_empty() { ann.points = Some(points); }
    } else if !value["paths"].is_null() { paths_valid = false; }
    let rects_valid = value["rects"].is_null() || value["rects"].as_array().is_some_and(|r| r.len() == ann.rects.len());
    rects_valid && paths_valid && (!ann.rects.is_empty() || ann.points.is_some())
}

/// 将 Zotero 平面或成对坐标数组转为点列。
fn path_points(path: &Value) -> Vec<[f64; 2]> {
    if let Ok(points) = serde_json::from_value::<Vec<[f64; 2]>>(path.clone()) { return points; }
    let Ok(flat) = serde_json::from_value::<Vec<f64>>(path.clone()) else { return Vec::new() };
    let (points, remainder) = flat.as_chunks::<2>();
    if !remainder.is_empty() { return Vec::new(); }
    points.to_vec()
}

/// 将 Zotero 数字或文本类型映射为批注类型。
pub(super) fn normalize_kind(ann: &mut ZoteroRawAnnotation) -> bool {
    let kind = match ann.kind.as_str() {
        "1" | "highlight" => "highlight", "2" | "note" => "note", "3" | "image" | "snapshot" => "snapshot",
        "4" | "ink" => "ink", "5" | "underline" => "underline", _ => return false,
    };
    ann.kind = kind.into();
    true
}

/// 查找 Zotero 缓存内的截图文件。
pub(super) fn resolve_image(root: &Path, ann: &ZoteroRawAnnotation) -> Option<String> {
    let raw = if ann.image_path.is_empty() { format!("cache/library/{}.png", ann.zotero_key) } else { ann.image_path.clone() };
    let root = root.canonicalize().ok()?;
    [root.join(&raw), root.join("storage").join(&ann.zotero_key).join(&raw)].iter()
        .filter_map(|p| p.canonicalize().ok()).find(|p| p.starts_with(&root) && p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}
