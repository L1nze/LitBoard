//! PDF 批注增量写回器：向原 PDF 末尾追加批注对象、更新页 `/Annots` 与增量 xref。

use crate::dict::{encode_utf16_hex, extract_array, find_bytes, parse_refs};
use crate::parser::{ParsedPdf, parse_pdf};
use crate::types::{
    RawPdfAnnotation, RawPdfAnnotationKind, WriteAnnotationsOptions, WriteAnnotationsResult,
};
use crate::PdfSysError;
use std::collections::{HashMap, HashSet};

/// 将新批注按 PDF 增量更新格式追加到原文件末尾（已存在 `/NM` 自动跳过）。
pub(crate) fn write_annotations_incremental(
    bytes: &[u8],
    annotations: &[RawPdfAnnotation],
    options: WriteAnnotationsOptions,
) -> Result<WriteAnnotationsResult, PdfSysError> {
    let parsed = parse_pdf(bytes)?;
    let (by_page, mut skipped) = group_writable_annotations(&parsed, annotations, options);
    let mut out = bytes.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let mut next_obj = parsed.objects.keys().copied().max().unwrap_or(0) + 1;
    let mut entries: Vec<(u32, usize)> = Vec::new();
    let mut written = 0usize;

    for (page_idx, items) in by_page {
        let (w, s) =
            append_page_annots(&parsed, page_idx, &items, &mut out, &mut next_obj, &mut entries)?;
        written += w;
        skipped += s;
    }
    if written > 0 {
        append_incremental_xref(&mut out, bytes, next_obj, &entries);
    }
    Ok(WriteAnnotationsResult {
        bytes: out,
        written,
        skipped,
    })
}

/// 过滤可写批注并按 0 基页索引分组。
fn group_writable_annotations<'a>(
    parsed: &ParsedPdf,
    annotations: &'a [RawPdfAnnotation],
    options: WriteAnnotationsOptions,
) -> (HashMap<usize, Vec<&'a RawPdfAnnotation>>, usize) {
    let mut by_page: HashMap<usize, Vec<&'a RawPdfAnnotation>> = HashMap::new();
    let mut skipped = 0usize;
    for ann in annotations {
        let blocked = options.skip_ink_and_snapshot
            && matches!(
                ann.kind,
                RawPdfAnnotationKind::Ink | RawPdfAnnotationKind::Snapshot
            );
        if blocked || ann.page_index >= parsed.pages.len() || ann.rects.is_empty() {
            skipped += 1;
            continue;
        }
        by_page.entry(ann.page_index).or_default().push(ann);
    }
    (by_page, skipped)
}

/// 为单页追加批注间接对象并重写该页 `/Annots` 字典。
fn append_page_annots(
    parsed: &ParsedPdf,
    page_idx: usize,
    items: &[&RawPdfAnnotation],
    out: &mut Vec<u8>,
    next_obj: &mut u32,
    entries: &mut Vec<(u32, usize)>,
) -> Result<(usize, usize), PdfSysError> {
    let page = &parsed.pages[page_idx];
    let mut existing: HashSet<String> = page.annotations.iter().map(|a| a.id.clone()).collect();
    let page_obj = parsed
        .objects
        .get(&page.obj_num)
        .ok_or_else(|| PdfSysError::WriteFailed(format!("missing page object {}", page.obj_num)))?;
    let mut annot_ids = extract_array(&page_obj.dict, "/Annots")
        .map(parse_refs)
        .unwrap_or_default();
    let (mut written, mut skipped) = (0usize, 0usize);
    for ann in items {
        if !existing.insert(ann.id.clone()) {
            skipped += 1;
            continue;
        }
        let obj_id = *next_obj;
        *next_obj += 1;
        entries.push((obj_id, out.len()));
        out.extend_from_slice(format_annot_obj(obj_id, ann).as_bytes());
        annot_ids.push(obj_id);
        written += 1;
    }
    if written > 0 {
        entries.push((page.obj_num, out.len()));
        let updated = rewrite_page_annots(&page_obj.dict, &annot_ids);
        out.extend_from_slice(format!("{} 0 obj\n{updated}\nendobj\n", page.obj_num).as_bytes());
    }
    Ok((written, skipped))
}

/// 序列化单条批注间接对象。
fn format_annot_obj(obj_id: u32, ann: &RawPdfAnnotation) -> String {
    let subtype = match ann.kind {
        RawPdfAnnotationKind::Highlight => "/Highlight",
        RawPdfAnnotationKind::Underline => "/Underline",
        RawPdfAnnotationKind::Note => "/Text",
        RawPdfAnnotationKind::Ink => "/Ink",
        RawPdfAnnotationKind::Snapshot => "/Square",
    };
    let [r, g, b] = hex_to_rgb(&ann.color);
    let rect = union_rect(&ann.rects);
    let nm = encode_utf16_hex(&ann.id);
    let contents = encode_utf16_hex(&ann.comment);
    let author = encode_utf16_hex(if ann.author.is_empty() {
        "LitBoard"
    } else {
        &ann.author
    });
    let extra = format_kind_geometry(ann);
    format!(
        "{obj_id} 0 obj\n<< /Type /Annot /Subtype {subtype} /NM {nm} /T {author} /Contents {contents} /C [{r:.3} {g:.3} {b:.3}] /F 4 /Rect [{:.2} {:.2} {:.2} {:.2}]{extra} >>\nendobj\n",
        rect[0], rect[1], rect[2], rect[3]
    )
}

/// 生成各批注类型专属的几何或主题条目。
fn format_kind_geometry(ann: &RawPdfAnnotation) -> String {
    match ann.kind {
        RawPdfAnnotationKind::Highlight | RawPdfAnnotationKind::Underline => {
            let quads: Vec<String> = ann
                .rects
                .iter()
                .map(|r| {
                    format!(
                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                        r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]
                    )
                })
                .collect();
            format!(" /QuadPoints [{}]", quads.join(" "))
        }
        RawPdfAnnotationKind::Ink => {
            let pts: Vec<String> = ann
                .points
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|p| format!("{:.2} {:.2}", p[0], p[1]))
                .collect();
            format!(" /InkList [[{}]]", pts.join(" "))
        }
        RawPdfAnnotationKind::Snapshot => " /Subj (LitBoardSnapshot)".to_owned(),
        RawPdfAnnotationKind::Note => String::new(),
    }
}

/// 更新页字典中的 `/Annots` 引用列表（兼容内联数组与间接对象引用，不误吞后续字典条目）。
fn rewrite_page_annots(dict: &str, annot_ids: &[u32]) -> String {
    let refs: Vec<String> = annot_ids.iter().map(|id| format!("{id} 0 R")).collect();
    let entry = format!("/Annots [{}]", refs.join(" "));
    if let Some(start) = dict.find("/Annots") {
        let after = &dict[start + "/Annots".len()..];
        let trimmed = after.trim_start();
        let ws = after.len() - trimmed.len();
        if trimmed.starts_with('[')
            && let Some(rel_end) = trimmed.find(']')
        {
            let tail_start = start + "/Annots".len() + ws + rel_end + 1;
            return format!("{}{entry}{}", &dict[..start], &dict[tail_start..]);
        }
        if let Some(ref_len) = indirect_ref_prefix_len(trimmed) {
            let tail_start = start + "/Annots".len() + ws + ref_len;
            return format!("{}{entry}{}", &dict[..start], &dict[tail_start..]);
        }
    }
    if let Some(close) = dict.rfind(">>") {
        return format!("{} {entry} >>", &dict[..close]);
    }
    format!("{dict} {entry}")
}

/// 若字符串以 `<num> <gen> R` 开头则返回其字节长度。
fn indirect_ref_prefix_len(s: &str) -> Option<usize> {
    let mut parts = s.split_whitespace();
    let obj = parts.next()?;
    let gen_str = parts.next()?;
    let r_tok = parts.next()?;
    if r_tok != "R" || !obj.bytes().all(|b| b.is_ascii_digit()) || !gen_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let after_obj = s.find(obj)? + obj.len();
    let after_gen = after_obj + s[after_obj..].find(gen_str)? + gen_str.len();
    let after_r = after_gen + s[after_gen..].find('R')? + 1;
    Some(after_r)
}

/// 追加增量 xref 表与带 `/Prev` 的 trailer。
fn append_incremental_xref(
    out: &mut Vec<u8>,
    original: &[u8],
    size: u32,
    entries: &[(u32, usize)],
) {
    let text = String::from_utf8_lossy(original);
    let prev = text
        .rfind("startxref")
        .and_then(|p| text[p + 9..].split_whitespace().next())
        .and_then(|s| s.parse::<usize>().ok());
    let root = find_bytes(original, 0, b"/Root ")
        .map(|p| {
            String::from_utf8_lossy(&original[p + 6..])
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_else(|| "1 0 R".to_owned());
    let xref_offset = out.len();
    out.extend_from_slice(b"xref\n");
    for &(obj_num, offset) in entries {
        out.extend_from_slice(format!("{obj_num} 1\n{offset:010} 00000 n \n").as_bytes());
    }
    let prev_str = prev.map(|p| format!(" /Prev {p}")).unwrap_or_default();
    let trailer = format!(
        "trailer\n<< /Size {size} /Root {root}{prev_str} >>\nstartxref\n{xref_offset}\n%%EOF\n"
    );
    out.extend_from_slice(trailer.as_bytes());
}

/// 将 `#rrggbb` 转为 `[r, g, b]` 浮点数组。
fn hex_to_rgb(hex: &str) -> [f64; 3] {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return [1.0, 0.84, 0.0];
    }
    let parse = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0) as f64 / 255.0;
    [parse(&h[0..2]), parse(&h[2..4]), parse(&h[4..6])]
}

/// 合并多个矩形为外接包围盒。
fn union_rect(rects: &[[f64; 4]]) -> [f64; 4] {
    let mut out = rects[0];
    for r in &rects[1..] {
        out[0] = out[0].min(r[0]);
        out[1] = out[1].min(r[1]);
        out[2] = out[2].max(r[2]);
        out[3] = out[3].max(r[3]);
    }
    out
}
