//! 后台异步全文索引构建调度器（支持进度回报、独立取消、单次抽字与指纹增量跳过）。

#![forbid(unsafe_code)]

use crate::actions_library::now_millis;
use crate::agent_commands::wake_cpui;
use crate::runner::SharedWaker;
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_net::CancelToken;
use litboard_pdf_sys::PdfTextSource;
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::EpubDocument;
use litboard_search::{FulltextEntry, SharedFulltextStore};
use litboard_types::PaperId;
use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::UNIX_EPOCH;

/// 单附件最大索引页数上限。
const MAX_FULLTEXT_PAGES: usize = 400;

/// 后台全文索引实时进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FulltextProgress {
    /// 已处理附件数。
    pub done: usize,
    /// 待处理附件总数。
    pub total: usize,
    /// 本次新写入附件数。
    pub indexed: usize,
    /// 指纹未变跳过附件数。
    pub skipped: usize,
}

/// 后台全文索引结束汇总。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FulltextBuildSummary {
    /// 实际处理条目数。
    pub done: usize,
    /// 计划处理总数。
    pub total: usize,
    /// 本次新写入附件数。
    pub indexed: usize,
    /// 指纹未变跳过附件数。
    pub skipped: usize,
    /// 是否由用户取消提前结束。
    pub cancelled: bool,
}

/// 单条待索引附件的冻结只读任务项。
struct IndexTarget {
    paper_id: String,
    attachment_id: String,
    kind: String,
    path: String,
    fingerprint: String,
    fallback_text: String,
    allow_fallback: bool,
}

/// 收集全库或选中论文的待索引附件清单。
fn collect_targets(ws: &WorkspaceSnapshot, ids: Option<&[PaperId]>, allow_fallback: bool) -> Vec<IndexTarget> {
    let filter: Option<HashSet<&str>> = ids.map(|list| list.iter().map(PaperId::as_str).collect());
    let mut out = Vec::new();
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        if let Some(set) = &filter && !set.contains(paper.id.as_str()) { continue; }
        out.extend(paper_targets(paper, allow_fallback));
    }
    out
}

/// 提取单篇文献的全部 PDF/EPUB 索引目标。
fn paper_targets(paper: &PaperSnapshot, allow_fallback: bool) -> Vec<IndexTarget> {
    let fallback = format!("{} {} {} {}", paper.title, paper.abstract_text, paper.notes, paper.venue);
    let mut list: Vec<IndexTarget> = paper.attachments.iter()
        .filter(|a| matches!(a.kind.as_str(), "pdf" | "epub"))
        .map(|a| IndexTarget {
            paper_id: paper.id.as_str().to_owned(), attachment_id: a.id.as_str().to_owned(),
            kind: a.kind.clone(), path: a.path.clone(),
            fingerprint: compute_fingerprint(&paper.key, &a.fingerprint, &a.path),
            fallback_text: fallback.clone(), allow_fallback,
        }).collect();
    if list.is_empty() && !paper.pdf_path.is_empty() {
        list.push(IndexTarget {
            paper_id: paper.id.as_str().to_owned(), attachment_id: format!("att_{}", paper.id.as_str()),
            kind: if paper.pdf_path.to_ascii_lowercase().ends_with(".epub") { "epub" } else { "pdf" }.into(),
            path: paper.pdf_path.clone(),
            fingerprint: compute_fingerprint(&paper.key, "", &paper.pdf_path),
            fallback_text: fallback, allow_fallback,
        });
    }
    list
}

/// 基于附件哈希或磁盘大小与修改时间生成稳定指纹。
fn compute_fingerprint(paper_key: &str, att_fp: &str, path: &str) -> String {
    if !att_fp.trim().is_empty() { return att_fp.trim().to_owned(); }
    if let Ok(meta) = fs::metadata(path) {
        let mtime = meta.modified().ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis());
        return format!("v2:{}:{mtime}", meta.len());
    }
    format!("{paper_key}:{path}")
}

/// 判断已有索引是否未变更或属 OCR 成果从而跳过重抽。
fn should_skip_existing(store: &SharedFulltextStore, t: &IndexTarget, force: bool) -> bool {
    let Ok(Some(meta)) = store.with_store(|s| s.entry_meta(&t.paper_id, &t.attachment_id)) else {
        return false;
    };
    if !meta.has_pages { return false; }
    if meta.method == "ocr" && !force { return true; }
    !force && !meta.fingerprint.is_empty() && meta.fingerprint == t.fingerprint
}

/// 无锁读取文件并单次提取逐页纯文本（必要时回退元数据）。
fn extract_target_pages(t: &IndexTarget,cancel:&CancelToken) -> Option<Vec<String>> {
    if let Ok(bytes) = fs::read(&t.path) {
        if t.kind == "pdf" && let Ok(doc) = PdfTextSource::open(&bytes) {
            let mut pages = Vec::new();
            for i in 0..doc.page_count().min(MAX_FULLTEXT_PAGES) {
                if cancel.is_cancelled() {return None;}
                pages.push(doc.read(i,false).map(|p|p.0).unwrap_or_default());
            }
            if pages.iter().any(|p| !p.trim().is_empty()) { return Some(pages); }
        }
        if t.kind == "epub" && let Ok(doc) = EpubDocument::open(&bytes) {
            let pages: Vec<String> = (0..doc.page_count().min(MAX_FULLTEXT_PAGES))
                .filter_map(|i| doc.research_page_text(i).ok()).collect();
            if pages.iter().any(|p| !p.trim().is_empty()) { return Some(pages); }
        }
    }
    t.allow_fallback.then(|| vec![t.fallback_text.clone()])
}

/// 在后台线程逐个抽字并按单条短锁写入全文库。
fn run_fulltext_worker(
    store: Arc<SharedFulltextStore>, targets: Vec<IndexTarget>, force: bool,
    cancel: CancelToken, tx: Sender<BgJobResult>, waker: Option<SharedWaker>,
) -> BgJobResult {
    let total = targets.len();
    let (mut done, mut indexed, mut skipped) = (0usize, 0usize, 0usize);
    for t in targets {
        if cancel.is_cancelled() {
            return BgJobResult::FulltextDone(FulltextBuildSummary { done, total, indexed, skipped, cancelled: true });
        }
        if should_skip_existing(&store, &t, force) {
            skipped += 1;
        } else if let Some(pages) = extract_target_pages(&t, &cancel) {
            if cancel.is_cancelled() {
                return BgJobResult::FulltextDone(FulltextBuildSummary { done, total, indexed, skipped, cancelled: true });
            }
            let entry = FulltextEntry {
                paper_id: t.paper_id, attachment_id: t.attachment_id, fingerprint: t.fingerprint,
                method: if t.kind == "epub" { "epub".into() } else { "extract".into() },
                pages, updated_at: now_millis(),
            };
            if store.with_store(|s| s.put(&entry)).is_ok() { indexed += 1; }
        }
        done += 1;
        let _ = tx.send(BgJobResult::FulltextProgress(FulltextProgress { done, total, indexed, skipped }));
        wake_cpui(&waker);
    }
    BgJobResult::FulltextDone(FulltextBuildSummary { done, total, indexed, skipped, cancelled: false })
}

impl AppState {
    /// 启动后台全文索引构建（主线程零阻塞并持续回报进度）。
    pub(crate) fn start_fulltext_build_job(
        &mut self, paper_ids: Option<Vec<PaperId>>, force: bool, allow_fallback: bool, fx: &mut DispatchEffects,
    ) {
        if self.settings_rt.bg.fulltext_busy {
            fx.toast = Some("全文索引正在后台构建中…".into());
            return;
        }
        self.pause_auto_index(paper_ids.is_some());
        self.ensure_fulltext_loaded();
        let Some(store) = self.fulltext.clone() else {
            self.view.settings.pdf_index_status = "全文存储初始化失败".into();
            return;
        };
        let targets = collect_targets(self.workspace_ref(), paper_ids.as_deref(), allow_fallback);
        if targets.is_empty() {
            let msg = if allow_fallback { "全文索引构建完成：处理 0 份附件" } else { "未提取到可索引的本地 PDF/EPUB 正文" };
            self.view.settings.pdf_index_status = msg.into();
            fx.toast = Some(msg.into());
            return;
        }
        self.start_index_progress(targets.len(),fx);
        self.settings_rt.bg.spawn_fulltext(move |cancel, tx, waker| {
            run_fulltext_worker(store, targets, force, cancel, tx, waker)
        });
    }

    /// 显示本次手动索引进度。
    fn start_index_progress(&mut self,total:usize,fx:&mut DispatchEffects) {
        self.settings_rt.bg.fulltext_busy = true;
        self.view.settings.pdf_index_running = true;
        self.view.settings.pdf_index_done = 0;
        self.view.settings.pdf_index_total = total;
        self.view.settings.pdf_index_status = format!("后台构建全文索引：0 / {total}…");
        fx.toast = Some(format!("已在后台开始构建全文索引（共 {total} 份附件）"));
    }

    /// 取消进行中的后台全文索引构建任务。
    pub(crate) fn handle_cancel_fulltext(&mut self, fx: &mut DispatchEffects) {
        if self.settings_rt.bg.cancel_fulltext() {
            self.view.settings.pdf_index_status = "正在取消全文索引构建…".into();
            fx.toast = Some("正在取消全文索引构建…".into());
        }
    }

    /// 应用单步后台全文索引进度到设置页与主底栏。
    pub(crate) fn on_fulltext_progress(&mut self, p: FulltextProgress) {
        self.view.settings.pdf_index_done = p.done;
        self.view.settings.pdf_index_total = p.total;
        self.view.settings.pdf_index_status = format!(
            "后台构建全文索引：{} / {}（已建 {}，跳过 {}）", p.done, p.total, p.indexed, p.skipped
        );
    }

    /// 应用后台全文索引完成或取消汇总并刷新统计。
    pub(crate) fn on_fulltext_done(&mut self, s: FulltextBuildSummary, fx: &mut DispatchEffects) {
        self.settings_rt.bg.fulltext_busy = false;
        self.settings_rt.bg.fulltext_cancel = None;
        self.view.settings.pdf_index_running = false;
        self.view.settings.pdf_index_done = s.done;
        self.view.settings.pdf_index_total = s.total;
        self.view.settings.pdf_index_stats = self.fulltext_stats_text();
        let msg = if s.cancelled {
            format!("已取消全文索引：处理 {}/{} 份（已建 {}，跳过 {}）", s.done, s.total, s.indexed, s.skipped)
        } else if s.skipped > 0 {
            format!("全文索引构建完成：已建 {} 份，跳过未变更 {} 份", s.indexed, s.skipped)
        } else if s.indexed > 0 {
            format!("全文索引构建完成：已建 {} 份附件", s.indexed)
        } else {
            "全文索引构建完成：未提取到可索引的本地 PDF/EPUB 正文".into()
        };
        self.view.settings.pdf_index_status = msg.clone();
        fx.toast = Some(msg);
    }
}
