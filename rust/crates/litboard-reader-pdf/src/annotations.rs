//! PDF 批注模型转换、指纹去重与增量写回封装。

use crate::map_sys_err;
use litboard_pdf_sys::{
    PdfBackend, RawPdfAnnotation, RawPdfAnnotationKind, WriteAnnotationsOptions,
};
use litboard_reader_core::{AnnotationKind, AnnotationPosition, ReaderAnnotation, ReaderError};
use std::collections::HashSet;

/// PDF 批注增量写回结果摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationWriteSummary {
    /// 写回后的完整 PDF 字节流。
    pub bytes: Vec<u8>,
    /// 本次新写入批注条数。
    pub written: usize,
    /// 本次跳过的重复或无效批注条数。
    pub skipped: usize,
}

/// 将底层 `RawPdfAnnotation` 转换为统一 `ReaderAnnotation`。
pub(crate) fn raw_to_reader(raw: RawPdfAnnotation) -> ReaderAnnotation {
    let kind = match raw.kind {
        RawPdfAnnotationKind::Highlight => AnnotationKind::Highlight,
        RawPdfAnnotationKind::Underline => AnnotationKind::Underline,
        RawPdfAnnotationKind::Note => AnnotationKind::Note,
        RawPdfAnnotationKind::Ink => AnnotationKind::Ink,
        RawPdfAnnotationKind::Snapshot => AnnotationKind::Snapshot,
    };
    ReaderAnnotation {
        id: raw.id,
        kind,
        color: raw.color,
        attachment_id: String::new(),
        tags: Vec::new(),
        text: String::new(),
        comment: raw.comment,
        position: AnnotationPosition {
            page_index: Some(raw.page_index),
            rects: raw.rects,
            cfi: None,
            text_anchor: None,
            points: raw.points,
        },
        created_at: 0,
        updated_at: 0,
        image_path: None,
        source_library_id: None,
        zotero_key: None,
        source_status: None,
    }
}

/// 将统一 `ReaderAnnotation` 转换为底层 `RawPdfAnnotation`。
pub(crate) fn reader_to_raw(ann: &ReaderAnnotation) -> Option<RawPdfAnnotation> {
    let page_index = ann.position.page_index?;
    let kind = match ann.kind {
        AnnotationKind::Highlight => RawPdfAnnotationKind::Highlight,
        AnnotationKind::Underline => RawPdfAnnotationKind::Underline,
        AnnotationKind::Note => RawPdfAnnotationKind::Note,
        AnnotationKind::Ink => RawPdfAnnotationKind::Ink,
        AnnotationKind::Snapshot => RawPdfAnnotationKind::Snapshot,
    };
    let comment = if ann.comment.is_empty() {
        ann.text.clone()
    } else {
        ann.comment.clone()
    };
    Some(RawPdfAnnotation {
        id: ann.id.clone(),
        kind,
        color: ann.color.clone(),
        page_index,
        rects: ann.position.rects.clone(),
        points: ann.position.points.clone(),
        comment,
        author: "LitBoard".to_owned(),
    })
}

/// 按 ID 与批注指纹合并去重外部与本地批注列表。
pub fn merge_annotations_by_fingerprint(
    existing: &[ReaderAnnotation],
    incoming: &[ReaderAnnotation],
) -> Vec<ReaderAnnotation> {
    let mut out = existing.to_vec();
    let mut ids: HashSet<String> = existing.iter().map(|a| a.id.clone()).collect();
    let mut fps: HashSet<String> = existing.iter().map(ReaderAnnotation::fingerprint).collect();
    for ann in incoming {
        let fp = ann.fingerprint();
        if ids.insert(ann.id.clone()) && fps.insert(fp) {
            out.push(ann.clone());
        }
    }
    out
}

/// 通过 `PdfBackend` 将批注列表增量写回 PDF 字节流。
pub fn write_annotations_to_pdf<B: PdfBackend>(
    backend: &B,
    pdf_bytes: &[u8],
    annotations: &[ReaderAnnotation],
    skip_ink_and_snapshot: bool,
) -> Result<AnnotationWriteSummary, ReaderError> {
    let mut raw_list = Vec::new();
    let mut invalid = 0usize;
    for ann in annotations {
        if let Some(raw) = reader_to_raw(ann) {
            raw_list.push(raw);
        } else {
            invalid += 1;
        }
    }
    let result = backend
        .write_annotations(
            pdf_bytes,
            &raw_list,
            WriteAnnotationsOptions {
                skip_ink_and_snapshot,
            },
        )
        .map_err(map_sys_err)?;
    Ok(AnnotationWriteSummary {
        bytes: result.bytes,
        written: result.written,
        skipped: result.skipped + invalid,
    })
}
