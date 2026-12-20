//! PDF 批注读取与增量写回子模块：解析 `/Annots` 字典并导出增量写回入口。

use crate::dict::{
    extract_array, extract_box, extract_pdf_string, find_dict_value, parse_f64_list, parse_refs,
};
use crate::parser::PdfObject;
use crate::types::{RawPdfAnnotation, RawPdfAnnotationKind};
use std::collections::HashMap;

pub(crate) use crate::annot_write::write_annotations_incremental;

/// 解析单页 `/Annots` 数组中的全部受支持批注。
pub(crate) fn parse_page_annotations(
    objects: &HashMap<u32, PdfObject>,
    page_dict: &str,
    page_index: usize,
) -> Vec<RawPdfAnnotation> {
    let Some(annots_arr) = extract_array(page_dict, "/Annots") else {
        return Vec::new();
    };
    parse_refs(annots_arr)
        .into_iter()
        .filter_map(|id| {
            objects
                .get(&id)
                .and_then(|o| parse_annot_obj(id, &o.dict, page_index))
        })
        .collect()
}

/// 将单个批注间接对象字典映射为 `RawPdfAnnotation`。
fn parse_annot_obj(obj_id: u32, dict: &str, page_index: usize) -> Option<RawPdfAnnotation> {
    let kind = detect_annot_kind(dict)?;
    let id = extract_pdf_string(dict, "/NM").unwrap_or_else(|| format!("pdf-{page_index}-{obj_id}"));
    let comment = extract_pdf_string(dict, "/Contents").unwrap_or_default();
    let author = extract_pdf_string(dict, "/T").unwrap_or_default();
    let color = extract_array(dict, "/C")
        .map(rgb_array_to_hex)
        .unwrap_or_else(|| "#ffd400".to_owned());
    let rects = parse_annot_rects(dict);
    let points = if kind == RawPdfAnnotationKind::Ink {
        extract_array(dict, "/InkList").map(parse_ink_points)
    } else {
        None
    };
    Some(RawPdfAnnotation {
        id,
        kind,
        color,
        page_index,
        rects,
        points,
        comment,
        author,
    })
}

/// 识别 PDF `/Subtype` 及截图批注标记。
fn detect_annot_kind(dict: &str) -> Option<RawPdfAnnotationKind> {
    let subtype = find_dict_value(dict, "/Subtype")?.trim_start();
    if subtype.starts_with("/Highlight") {
        Some(RawPdfAnnotationKind::Highlight)
    } else if subtype.starts_with("/Underline") || subtype.starts_with("/Squiggly") {
        Some(RawPdfAnnotationKind::Underline)
    } else if subtype.starts_with("/Text") {
        Some(RawPdfAnnotationKind::Note)
    } else if subtype.starts_with("/Ink") {
        Some(RawPdfAnnotationKind::Ink)
    } else if subtype.starts_with("/Square")
        && extract_pdf_string(dict, "/Subj").as_deref() == Some("LitBoardSnapshot")
    {
        Some(RawPdfAnnotationKind::Snapshot)
    } else {
        None
    }
}

/// 提取批注的 `/QuadPoints` 或 `/Rect`。
fn parse_annot_rects(dict: &str) -> Vec<[f64; 4]> {
    if let Some(qp) = extract_array(dict, "/QuadPoints") {
        let rects: Vec<[f64; 4]> = parse_f64_list(qp)
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| {
                let min_x = c[0].min(c[2]).min(c[4]).min(c[6]);
                let max_x = c[0].max(c[2]).max(c[4]).max(c[6]);
                let min_y = c[1].min(c[3]).min(c[5]).min(c[7]);
                let max_y = c[1].max(c[3]).max(c[5]).max(c[7]);
                [min_x, min_y, max_x, max_y]
            })
            .collect();
        if !rects.is_empty() {
            return rects;
        }
    }
    extract_box(dict, "/Rect").map(|r| vec![r]).unwrap_or_default()
}

/// 解析 `/InkList` 轨迹点列。
fn parse_ink_points(raw: &str) -> Vec<[f64; 2]> {
    parse_f64_list(raw)
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| [c[0], c[1]])
        .collect()
}

/// 将 RGB 浮点数组转为 `#rrggbb`。
fn rgb_array_to_hex(raw: &str) -> String {
    let nums = parse_f64_list(raw);
    if nums.len() < 3 {
        return "#ffd400".to_owned();
    }
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", to_u8(nums[0]), to_u8(nums[1]), to_u8(nums[2]))
}
