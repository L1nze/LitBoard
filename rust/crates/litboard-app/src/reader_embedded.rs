//! 打开 PDF 后只读后台发现内嵌批注，确认后才提交库内记录。

use crate::actions_library::now_millis;
use crate::reader_services::{attachment_annotations, to_reader_annotation};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{AnnotationPositionSnapshot, AnnotationSnapshot, PaperSnapshot, normalize_paper};
use litboard_reader_core::{AnnotationKind, ReaderAnnotation, ReaderDocument};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// 后台结果只归属本次打开的标签，关闭标签会丢弃接收端。
pub(crate) enum EmbeddedScan {
    Running(Receiver<Result<Vec<ReaderAnnotation>, String>>),
    Ready(Vec<ReaderAnnotation>),
}

impl AppState {
    /// 复用已打开的冻结文档，后台扫描与源文件写回无关。
    pub(crate) fn start_embedded_scan(&mut self, id: &str) {
        let Some(LoadedReaderDoc::Pdf(pdf, Some(_))) = self.open_docs.get(id) else { return };
        let pdf = pdf.clone();
        let (tx, rx) = mpsc::channel();
        let waker = self.integrations.waker.clone();
        let thread = std::thread::Builder::new().name("reader-annotations".into()).spawn(move || {
            let result = pdf.annotations().map_err(|err| err.to_string());
            if tx.send(result).is_ok() && let Ok(slot) = waker.lock() && let Some(waker) = slot.as_ref() { waker.wake(); }
        });
        if thread.is_ok() {
            self.embedded_scans.insert(id.to_owned(), EmbeddedScan::Running(rx));
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) { tab.embedded_annotation_scanning = true; }
        } else { self.push_issue("warn", "无法启动 PDF 内嵌批注检测"); }
    }

    /// 接收后台扫描结果，仅活跃生命周期内的标签显示提示。
    pub(crate) fn poll_embedded_scans(&mut self) {
        self.embedded_scans.retain(|id, _| self.view.reader_tabs.iter().any(|t| &t.id == id));
        let completed: Vec<_> = self.embedded_scans.iter().filter_map(|(id, scan)| {
            let EmbeddedScan::Running(rx) = scan else { return None };
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("PDF 内嵌批注检测线程异常退出".into()),
            };
            Some((id.clone(), result))
        }).collect();
        for (id, result) in completed {
            self.embedded_scans.remove(&id);
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) { tab.embedded_annotation_scanning = false; }
            match result {
                Ok(found) => self.offer_embedded_annotations(&id, found),
                Err(err) => self.push_issue("warn", format!("检测 PDF 内嵌批注失败：{err}")),
            }
        }
    }

    /// 只有打开的附件仍属于原文献时才接受扫描结果。
    fn embedded_target(&self, id: &str) -> Option<(PaperSnapshot, String)> {
        let tab = self.view.reader_tabs.iter().find(|t| t.id == id)?;
        let LoadedReaderDoc::Pdf(_, Some(path)) = self.open_docs.get(id)? else { return None };
        let paper = self.find_paper_clone(&tab.paper_id)?;
        if paper.deleted_at.is_some() || !paper.attachments.iter().any(|a| a.id.as_str() == tab.attachment_id && std::path::Path::new(&a.path) == path) { return None; }
        Some((paper, tab.attachment_id.clone()))
    }

    /// 筛选当前附件的新内嵌批注并展示待导入数量。
    fn offer_embedded_annotations(&mut self, id: &str, found: Vec<ReaderAnnotation>) {
        let Some((paper, att)) = self.embedded_target(id) else { return };
        let candidates = fresh_annotations(&paper, &att, &found);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) { tab.embedded_annotation_count = candidates.len(); }
        if !candidates.is_empty() { self.embedded_scans.insert(id.to_owned(), EmbeddedScan::Ready(candidates)); }
    }

    /// 用户点击导入时重新去重，并通过正常保存路径落盘。
    pub(crate) fn confirm_embedded_annotations(&mut self, id: &str, import: bool, fx: &mut DispatchEffects) {
        if !import { self.clear_embedded_offer(id); return; }
        let Some(EmbeddedScan::Ready(found)) = self.embedded_scans.get(id) else { return };
        let Some((mut paper, att)) = self.embedded_target(id) else {
            self.clear_embedded_offer(id);
            fx.toast = Some("附件已变化，未导入批注".into());
            return;
        };
        let fresh = fresh_annotations(&paper, &att, found);
        let count = fresh.len();
        if count == 0 {
            if self.has_unsaved_library_changes() && let Err(err) = self.retry_library_save() { fx.toast = Some(err); return; }
            self.clear_embedded_offer(id);
            return;
        }
        let now = now_millis();
        let mut ids: HashSet<_> = paper.pdf_annotations.iter().map(|a| a.id.clone()).collect();
        for annotation in fresh {
            let mut snapshot = snapshot(annotation, &att, now);
            while !ids.insert(snapshot.id.clone()) { snapshot.id = format!("ann_{now}_{}", self.next_seq()); }
            paper.pdf_annotations.push(snapshot);
        }
        paper.updated_at = now;
        normalize_paper(&mut paper);
        let pid = paper.id.clone();
        if !self.persist_paper_action(paper, fx) { return; }
        self.clear_embedded_offer(id);
        self.sync_reader_tab_annotations(id, &pid);
        fx.toast = Some(format!("已导入 {count} 条 PDF 内嵌批注"));
    }

    /// 清除内嵌批注待确认结果及检测状态。
    fn clear_embedded_offer(&mut self, id: &str) {
        self.embedded_scans.remove(id);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) {
            tab.embedded_annotation_count = 0;
            tab.embedded_annotation_scanning = false;
        }
    }
}

/// PDF 标准批注不含摘录文本；同附件的已有精确选区也参与去重。
fn fresh_annotations(paper: &PaperSnapshot, att: &str, found: &[ReaderAnnotation]) -> Vec<ReaderAnnotation> {
    let existing: Vec<_> = attachment_annotations(paper, att).map(to_reader_annotation).collect();
    let mut ids: HashSet<_> = existing.iter().map(|a| a.id.clone()).collect();
    let mut fingerprints: HashSet<_> = existing.into_iter().map(|mut a| { a.text.clear(); a.fingerprint() }).collect();
    let mut fresh = Vec::new();
    for annotation in found {
        if !matches!(annotation.kind, AnnotationKind::Highlight | AnnotationKind::Underline | AnnotationKind::Note) { continue; }
        if annotation.position.page_index.is_none() || annotation.position.rects.is_empty() { continue; }
        let mut ann = annotation.clone();
        ann.attachment_id = att.to_owned();
        let fp = ann.fingerprint();
        if !ids.contains(&ann.id) && !fingerprints.contains(&fp) {
            ids.insert(ann.id.clone());
            fingerprints.insert(fp);
            fresh.push(ann);
        }
    }
    fresh
}

/// 将阅读器批注转换为关联附件的库内记录。
fn snapshot(ann: ReaderAnnotation, att: &str, now: i64) -> AnnotationSnapshot {
    AnnotationSnapshot { id: ann.id, attachment_id: att.to_owned(), kind: ann.kind.as_str().to_owned(), color: ann.color,
        text: ann.text, comment: ann.comment, tags: ann.tags,
        position: AnnotationPositionSnapshot { page_index: ann.position.page_index.map(|i| i as i64), rects: ann.position.rects,
            cfi: None, text_anchor: None, points: ann.position.points },
        created_at: now, updated_at: now, source_library_id: None, zotero_key: None, image_path: None,
        source_status: None, cloud_name: None, cloud_hash: None, cloud_size: None }
}
