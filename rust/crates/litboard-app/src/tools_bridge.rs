//! 后端专业能力桥接：引文生成、多格式导出、SQLite 全文检索、AI 会话存储与 PDF/EPUB 阅读器。

use crate::reader_services::{
    detect_scanned_no_text, project_all_page_ann_overlays, project_page_ann_overlays,
    project_attachment_annotations, reader_attachment, render_doc_cpui_bitmap,
};
use litboard_agent::{PermissionMode, SessionStore};
use litboard_citation::{export_bibtex, export_csl_json, export_ris};
#[path = "citation_text.rs"]
mod citation_text;
pub use citation_text::{build_citation_previews, format_citation};
pub(crate) use citation_text::{citation_bibliography, citation_plain_text};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::ReaderDocument;
#[path = "reader_find.rs"]
mod reader_find;
#[path = "reader_render.rs"]
pub(crate) mod reader_render;
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::{PdfDocument, select_between_points, select_in_rect};
use litboard_search::{FulltextEntry, FulltextSearchOptions, FulltextStore};
use litboard_ui::reader_types::{ReaderPaperTheme, ReaderPopoverState, ReaderToolMode};
use litboard_ui::{
    AgentAttachmentChipView, AgentPanelState, AgentSessionSummaryView, ExportFormat, ReaderTabView,
};
use litboard_ui::ReaderFindState;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// 已打开的阅读器后端文档句柄（支持真实 PDFium PDF 与 EPUB）。
pub enum LoadedReaderDoc {
    /// 纯 Rust / PDFium 文档句柄及可选磁盘源文件路径（供批注写回）。
    Pdf(PdfDocument, Option<PathBuf>),
    /// 纯 Rust EPUB 文档句柄。
    Epub(EpubDocument),
}

impl LoadedReaderDoc {
    /// 返回页数或章节数。
    pub fn page_count(&self) -> usize { match self { Self::Pdf(d, _) => d.page_count(), Self::Epub(d) => d.page_count() } }
    /// 提取大纲标题列表。
    pub fn outline_titles(&self) -> Vec<String> {
        match self { Self::Pdf(d, _) => d.outline(), Self::Epub(d) => d.outline() }.unwrap_or_default().into_iter().map(|n| n.title).collect()
    }
    /// 复用当前页文字坐标生成正文。
    pub fn page_text(&self, page: usize) -> String {
        match self { Self::Pdf(d, _) => d.cached_page_text_geometry(page).map(|g| g.plain_text()), Self::Epub(d) => d.page_plain_text(page) }
            .unwrap_or_else(|e| format!("无法读取第 {} 页：{e}", page + 1))
    }
    /// 返回文字层对应的页面边界。
    pub fn page_bounds(&self, page: usize) -> [f64; 4] {
        match self {
            Self::Pdf(d, _) => d.cached_page_text_geometry(page).map(|g| g.bounds).unwrap_or([0.0, 0.0, 595.0, 842.0]),
            Self::Epub(_) => [0.0, 0.0, 595.0, 842.0],
        }
    }
    /// 一次读取全文档的占位尺寸。
    pub fn all_page_bounds(&self) -> Vec<[f64; 4]> {
        let count = self.page_count().max(1);
        match self {
            Self::Pdf(d, _) => d.page_layout_bounds(),
            Self::Epub(_) => vec![[0.0, 0.0, 595.0, 842.0]; count],
        }
    }
    /// 若当前处于缺少 `pdfium.dll` 的降级模式，返回显式中文提示。
    pub fn missing_pdfium_notice(&self) -> Option<String> {
        match self { Self::Pdf(d, _) => d.missing_pdfium_notice().map(str::to_owned), Self::Epub(_) => None }
    }

    /// 按阅读流起止归一化坐标（万分比 `0..=10000`）命中连续逐行字符选区（走几何缓存）。
    pub fn select_stream(&self, page: usize, start_bp: [u16; 2], end_bp: [u16; 2]) -> Option<(String, Vec<[f64; 4]>)> {
        let Self::Pdf(pdf, _) = self else { return None };
        let geom = pdf.cached_page_text_geometry(page).ok()?;
        let pw = (geom.bounds[2] - geom.bounds[0]).max(1.0);
        let ph = (geom.bounds[3] - geom.bounds[1]).max(1.0);
        let p0 = [f64::from(start_bp[0]) / 10_000.0 * pw, f64::from(start_bp[1]) / 10_000.0 * ph];
        let p1 = [f64::from(end_bp[0]) / 10_000.0 * pw, f64::from(end_bp[1]) / 10_000.0 * ph];
        let sel = select_between_points(&geom, p0, p1);
        Some(litboard_integrations::normalize_text_for_translation(&sel.text)).filter(|s| !s.is_empty()).map(|s| (s, sel.pdf_rects))
    }

    /// 将画布归一化拖拽矩形（万分比 `0..=10000`，顶左原点）反算为 PDF 点并命中字符级选区。
    pub fn select_rect(&self, page: usize, norm_bp: [u16; 4]) -> Option<(String, Vec<[f64; 4]>)> {
        let Self::Pdf(pdf, _) = self else { return None };
        let geom = pdf.cached_page_text_geometry(page).ok()?;
        let pw = (geom.bounds[2] - geom.bounds[0]).max(1.0);
        let ph = (geom.bounds[3] - geom.bounds[1]).max(1.0);
        let rect = [
            f64::from(norm_bp[0]) / 10_000.0 * pw, f64::from(norm_bp[1]) / 10_000.0 * ph,
            f64::from(norm_bp[2]) / 10_000.0 * pw, f64::from(norm_bp[3]) / 10_000.0 * ph,
        ];
        let sel = select_in_rect(&geom, rect);
        Some(litboard_integrations::normalize_text_for_translation(&sel.text)).filter(|s| !s.is_empty()).map(|s| (s, sel.pdf_rects))
    }

    /// 在指定 0 基页内返回检索词命中的精确 PDF 坐标高亮矩形列表。
    pub fn search_page_rects(&self, page: usize, query: &str) -> Vec<[f64; 4]> {
        match self { Self::Pdf(pdf, _) => pdf.search_page_rects(page, query).unwrap_or_default(), Self::Epub(_) => Vec::new() }
    }
}

/// 为同步调用者构建完整标签。
fn build_reader_tab(paper: &PaperSnapshot, doc: &LoadedReaderDoc, tab_id: String, title: String, kind: &str, path: Option<&Path>) -> ReaderTabView {
    let mut tab = empty_reader_tab(paper, tab_id, title, kind, path);
    tab.page_count = doc.page_count().max(1);
    tab.page_bounds_list = doc.all_page_bounds();
    tab.page_bounds = tab.page_bounds_list.first().copied().unwrap_or(tab.page_bounds);
    tab.page_text = doc.page_text(0);
    tab.outline = doc.outline_titles();
    tab.pdfium_notice = doc.missing_pdfium_notice();
    tab.is_scanned_no_text = detect_scanned_no_text(doc);
    tab.page_bitmap = render_doc_cpui_bitmap(doc, 0, 100);
    tab.bitmap_mode = tab.page_bitmap.is_some();
    if let Some(bmp) = tab.page_bitmap.clone() { tab.page_bitmaps.insert(0, bmp); tab.page_bitmap_lru.push(0); }
    tab
}
/// 初始化附件标签，等待文档数据。
pub(crate) fn empty_reader_tab(paper: &PaperSnapshot, tab_id: String, title: String, kind: &str, path: Option<&Path>) -> ReaderTabView {
    let att = reader_attachment(paper, &tab_id, path);
    ReaderTabView {
        id: tab_id, paper_id: paper.id.clone(), title, kind: kind.to_owned(),
        page_index: 0, page_count: 0, page_bounds: [0.0, 0.0, 595.0, 842.0], page_bounds_list: Vec::new(),
        page_text: String::new(), bitmap_mode: true, page_bitmap: None, page_bitmaps: BTreeMap::new(), page_bitmap_lru: Vec::new(), page_bitmap_zoom: 100,
        pdf_pages: BTreeMap::new(), pending_pdf_link: None, pdf_dragged: false, second_page_bitmap: None, pdfium_notice: None, zoom_pct: 100, zoom_dirty_at: None,
        render_dpr_x100: 150, viewport_w_px: 0, viewport_h_px: 0, viewport_origin: [0.0, 0.0], scroll_y: 0.0,
        pending_pdf_scroll: None, pdf_scroll_changed_at: None, pdf_scroll_area: None, pdf_scroll_x: 0.0,
        pdf_input_focused: false, pdf_outline_open: false, pdf_outline_tab: Default::default(), epub_viewport: None,
        pending_scroll_to_page: None, source_focus: None, fit_width_applied: false, rotation_deg: 0, paper_theme: ReaderPaperTheme::Original, spread_two_page: false,
        is_scanned_no_text: false, ocr_banner_dismissed: false, embedded_annotation_count: 0, embedded_annotation_scanning: false,
        tool_mode: ReaderToolMode::TextSelect, drag_page_index: None, drag_anchor_norm: None, drag_current_norm: None,
        selection_page_index: 0, selection_rects: Vec::new(), search_hit_rects: Vec::new(),
        page_ann_overlays: project_page_ann_overlays(paper, &att, 0), page_ann_overlays_map: project_all_page_ann_overlays(paper, &att),
        popover: ReaderPopoverState::default(), page_jump_input: "1".into(),
        outline: Vec::new(), search_query: String::new(), search_hits: Vec::new(), search_pages: Vec::new(), find: ReaderFindState::default(),
        excerpt_text: String::new(), excerpt_comment: String::new(), annot_kind: "highlight".into(),
        annot_color_hex: 0xffd400, write_back_pdf: false, vlm_result: String::new(), vlm_status: String::new(),
        translator_provider_label: String::new(), auto_translate: false, settings_synced: false,
        translate_target_lang: "zh-CN".into(), translate_api_key: String::new(),
        translate_result: String::new(), translate_status: String::new(), translation_request: None, translation_pending: false,
        ocr_running: false, ocr_progress_pct: 0, ocr_status: String::new(), ocr_mailbox: None,
        annotations: project_attachment_annotations(paper, &att), attachment_id: att,
    }
}
/// 打开实际附件并按路径校验身份。
pub fn open_real_reader_tab(paper: &PaperSnapshot, path: &Path, tab_id: &str, title: &str) -> Result<(LoadedReaderDoc, ReaderTabView), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("无法读取本地附件：{e}"))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let (doc, kind) = if ext == "pdf" {
        let pdf = PdfDocument::open(&bytes).map_err(|e| format!("无法解析 PDF：{e}"))?;
        (LoadedReaderDoc::Pdf(pdf, Some(path.to_path_buf())), "PDF")
    } else if ext == "epub" {
        let epub = EpubDocument::open(&bytes).map_err(|e| format!("无法解析 EPUB：{e}"))?;
        (LoadedReaderDoc::Epub(epub), "EPUB")
    } else {
        return Err(format!("不支持内置阅读器打开该格式：.{ext}"));
    };
    let tab = build_reader_tab(paper, &doc, tab_id.to_owned(), title.to_owned(), kind, Some(path));
    Ok((doc, tab))
}

/// 构建演示用的两页样本文档。
pub fn open_synthetic_reader_tab(paper: &PaperSnapshot, tab_id: &str, title: &str) -> (LoadedReaderDoc, ReaderTabView) {
    let abs = if paper.abstract_text.is_empty() { "No abstract recorded yet." } else { &paper.abstract_text };
    let note = if paper.notes.is_empty() { "Add reading notes or highlights on the right panel." } else { &paper.notes };
    let authors_line = format!("Authors: {}", paper.authors.join(", "));
    let venue_line = format!("Venue: {}  DOI: {}", paper.venue, paper.doi);
    let pages = [
        SamplePageSpec::new(595.0, 842.0, &[&paper.title, &authors_line, &venue_line, abs]),
        SamplePageSpec::new(595.0, 842.0, &["Reading Notes & Key Excerpts", note, &venue_line]),
    ];
    let bytes = build_sample_pdf(&paper.title, &pages, &[("1. Overview", 0), ("2. Notes", 1)]);
    let doc = LoadedReaderDoc::Pdf(PdfDocument::open(&bytes).expect("sample pdf"), None);
    let tab = build_reader_tab(paper, &doc, tab_id.to_owned(), title.to_owned(), "PDF", None);
    (doc, tab)
}

/// 兼容合成模式入口：按文献优先打开本地文件，缺失时回退示例 PDF。
pub fn open_reader_for_paper(paper: &PaperSnapshot, seq: usize) -> (LoadedReaderDoc, ReaderTabView) {
    let tab_id = format!("tab_{}_{seq}", paper.id.as_str());
    let local_path = paper.attachments.iter().find(|a| !a.path.is_empty()).map(|a| a.path.as_str())
        .or_else(|| (!paper.pdf_path.is_empty()).then_some(paper.pdf_path.as_str()));
    if let Some(p) = local_path && let Ok(pair) = open_real_reader_tab(paper, Path::new(p), &tab_id, &paper.title) {
        return pair;
    }
    open_synthetic_reader_tab(paper, &tab_id, &paper.title)
}

/// 按指定导出格式序列化当前文献列表或完整工作区（支持 CSV UTF-8 BOM）。
pub fn export_library_text(ws: &WorkspaceSnapshot, format: ExportFormat) -> String {
    if format == ExportFormat::JsonBackup { serde_json::to_string_pretty(ws).unwrap_or_else(|_| "{}".into()) } else { export_papers_text(&ws.papers, format) }
}

/// 按指定格式导出给定文献子集（供全库导出与多选批量导出共用）。
pub fn export_papers_text(papers: &[PaperSnapshot], format: ExportFormat) -> String {
    match format {
        ExportFormat::Bibtex => export_bibtex(papers), ExportFormat::Ris => export_ris(papers),
        ExportFormat::CslJson => export_csl_json(papers), ExportFormat::Csv => crate::governance_scan::export_csv(papers),
        ExportFormat::JsonBackup => serde_json::to_string_pretty(papers).unwrap_or_else(|_| "[]".into()),
    }
}

/// 真实库直连主库，仅演示使用内存。
pub fn init_fulltext_store(library_dir: Option<&Path>, ws: &WorkspaceSnapshot) -> Option<FulltextStore> {
    if let Some(dir) = library_dir { return FulltextStore::open_library(dir).ok(); }
    let store = FulltextStore::open_in_memory().ok()?;
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()).take(200) {
        let _ = store.put(&FulltextEntry { paper_id: p.id.as_str().to_owned(), attachment_id: format!("att_{}", p.id.as_str()), fingerprint: p.key.clone(), method: "extract".into(), pages: vec![format!("{} {} {} {}", p.title, p.abstract_text, p.notes, p.venue)], updated_at: p.updated_at });
    }
    Some(store)
}

/// 通过 `litboard-search` 执行全文检索，返回命中论文 ID 集合与状态文案。
pub fn run_fulltext_search(store: &FulltextStore, query: &str) -> (HashSet<String>, String) {
    if query.trim().is_empty() { return (HashSet::new(), "请输入正文关键词".into()); }
    match store.search(query, FulltextSearchOptions::default()) {
        Ok(res) => { let ids: HashSet<String> = res.hits.iter().map(|h| h.paper_id.clone()).collect(); let s = format!("全文命中 {} 篇", ids.len()); (ids, s) }
        Err(_) => (HashSet::new(), "全文索引未就绪".into()),
    }
}

/// 同步会话列表、助手消息和附件。
pub fn sync_agent_panel(store: &SessionStore, mode: PermissionMode, active_id: Option<&str>) -> AgentPanelState {
    sync_agent_panel_with(store, mode, active_id, |id| store.read(id).map_err(|e| e.to_string())).0
}

/// 使用同一会话快照投影消息和操作目标。
pub(crate) fn sync_agent_panel_with(
    store: &SessionStore, mode: PermissionMode, active_id: Option<&str>, load: impl FnOnce(&str) -> Result<litboard_agent::SessionDocument, String>,
) -> (AgentPanelState, Option<litboard_agent::SessionDocument>) {
    let mut sessions = store.list().unwrap_or_default();
    if sessions.is_empty() && store.create("学术文献调研会话", "gpt-4o-mini").is_ok() { sessions = store.list().unwrap_or_default(); }
    let chosen_id = active_id.filter(|id| sessions.iter().any(|s| s.id == *id)).map(str::to_owned).or_else(|| sessions.first().map(|s| s.id.clone()));
    let (doc, status_text) = match chosen_id.as_deref().map(load) {
        Some(Ok(doc)) => (Some(doc), String::new()),
        Some(Err(err)) => (None, err),
        None => (None, String::new()),
    };
    let saved_attachment_count = doc.as_ref().map_or(0, |d| d.attachments.len());
    let saved_attachments = doc.as_ref().map(crate::agent_link_projection::saved_attachments).unwrap_or_default();
    let messages = doc.as_ref().map(crate::agent_link_projection::project_agent_messages).unwrap_or_default();
    let mut sessions = sessions.into_iter().map(|s| AgentSessionSummaryView { id: s.id, title: s.title, msg_count: s.msg_count, updated_at: s.updated_at }).collect::<Vec<_>>();
    if let Some(doc) = &doc && let Some(s) = sessions.iter_mut().find(|s| s.id == doc.id) { s.msg_count = doc.messages.len(); }
    let panel = AgentPanelState { sessions, active_session_id: chosen_id, messages, saved_attachment_count, saved_attachments,
        permission_mode: permission_mode_label(mode).to_owned(), status_text, ..AgentPanelState::default() };
    (panel, doc)
}

/// 返回权限模式中文标签。
pub fn permission_mode_label(mode: PermissionMode) -> &'static str { match mode { PermissionMode::Auto => "权限：自动批准", PermissionMode::Ask => "权限：询问确认", PermissionMode::Full => "权限：完全访问" } }

/// 循环切换三档权限模式。
pub fn next_permission_mode(mode: PermissionMode) -> PermissionMode { match mode { PermissionMode::Auto => PermissionMode::Ask, PermissionMode::Ask => PermissionMode::Full, PermissionMode::Full => PermissionMode::Auto } }

/// 标记待发送附件的类型及大小。
pub fn describe_agent_attachment(path: &Path) -> AgentAttachmentChipView {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
    let kind = agent_attachment_type(path).1.to_owned();
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    AgentAttachmentChipView { name, kind, size_label: if bytes >= 1024 { format!("{} KB", bytes / 1024) } else { format!("{bytes} B") } }
}

/// 保存附件并返回用户消息中的说明。
pub fn persist_agent_file(store: &SessionStore, session_id: &str, path: &Path) -> Option<String> {
    let att = persist_agent_attachment(store, session_id, path)?;
    Some(format!("- `[{label}]` **{name}** (`{size} B`)", label = att.label, name = att.name, size = att.size))
}

/// 保存有大小上限的会话附件。
pub(crate) fn persist_agent_attachment(store: &SessionStore, session_id: &str, path: &Path) -> Option<litboard_agent::SessionAttachment> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("attachment.bin");
    let (mime, label) = agent_attachment_type(path);
    let limit = if mime.starts_with("image/") { 8 } else { 20 } * 1024 * 1024;
    let bytes = read_agent_attachment_bytes(path, limit)?;
    store.save_attachment(session_id, name, &bytes, mime, label).ok()
}

/// 读取普通文件并限制实际读取量。
pub(crate) fn read_agent_attachment_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit { return None; }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= limit).then_some(bytes)
}

/// 标注上传附件的媒体类型及文档格式。
fn agent_attachment_type(path: &Path) -> (&'static str, &'static str) {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => ("image/png", "图片"), "jpg" | "jpeg" => ("image/jpeg", "图片"), "webp" => ("image/webp", "图片"), "gif" => ("image/gif", "图片"),
        "txt" => ("text/plain", "文本"), "md" => ("text/markdown", "Markdown"), "pdf" => ("application/pdf", "PDF"),
        "csv" => ("text/csv", "文本"), "json" => ("application/json", "文本"), "epub" => ("application/epub+zip", "EPUB"),
        "docx" => ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "Word"),
        "xlsx" => ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "Excel"),
        "pptx" => ("application/vnd.openxmlformats-officedocument.presentationml.presentation", "PowerPoint"),
        _ => ("application/octet-stream", "文件"),
    }
}
