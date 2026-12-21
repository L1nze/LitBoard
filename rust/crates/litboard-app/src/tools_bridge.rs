//! 后端专业能力桥接：引文生成、多格式导出、SQLite 全文检索、AI 会话存储与 PDF/EPUB 阅读器。

use crate::reader_services::{
    detect_scanned_no_text, project_all_page_ann_overlays, project_page_ann_overlays,
    project_paper_annotations, render_doc_cpui_bitmap,
};
use litboard_agent::{PermissionMode, SessionDocument, SessionStore};
use litboard_citation::{export_bibtex, export_csl_json, export_ris, format_gbt7714};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::{ReaderDocument, SearchOptions};
use litboard_reader_epub::EpubDocument;
use litboard_reader_pdf::{PdfDocument, select_between_points, select_in_rect};
use litboard_search::{FulltextEntry, FulltextSearchOptions, FulltextStore};
use litboard_ui::reader_types::{ReaderPaperTheme, ReaderPopoverState, ReaderToolMode};
use litboard_ui::{
    AgentAttachmentChipView, AgentMessageView, AgentPanelState, AgentSessionSummaryView,
    AgentToolCallView, CitationStyle, ExportFormat, ReaderTabView,
};
use rusqlite::{Connection, OpenFlags};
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
    /// 读取指定 0 基页的纯文本内容。
    pub fn page_text(&self, page: usize) -> String {
        match self { Self::Pdf(d, _) => d.page_plain_text(page), Self::Epub(d) => d.page_plain_text(page) }
            .unwrap_or_else(|e| format!("无法读取第 {} 页：{e}", page + 1))
    }
    /// 返回指定 0 基页的 PDF 逻辑边界 `[x0, y0, x1, y1]`（点单位）。
    pub fn page_bounds(&self, page: usize) -> [f64; 4] {
        match self {
            Self::Pdf(d, _) => d.page_text_geometry(page).map(|g| g.bounds).unwrap_or([0.0, 0.0, 595.0, 842.0]),
            Self::Epub(_) => [0.0, 0.0, 595.0, 842.0],
        }
    }
    /// 一次性读取全文档每页轻量逻辑尺寸（走 `viewport` 页信息，不触发全文字符解析）。
    pub fn all_page_bounds(&self) -> Vec<[f64; 4]> {
        let count = self.page_count().max(1);
        match self {
            Self::Pdf(d, _) => (0..count).map(|i| {
                d.viewport(i, 1.0, 0).map(|v| [0.0, 0.0, v.width, v.height]).unwrap_or([0.0, 0.0, 595.0, 842.0])
            }).collect(),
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

    /// 在文档内执行检索并返回摘要片段列表。
    pub fn search_hits(&self, query: &str) -> Vec<String> {
        if query.trim().is_empty() { return Vec::new(); }
        let opts = SearchOptions { case_sensitive: false, whole_word: false, limit: 8 };
        let hits = match self { Self::Pdf(d, _) => d.search(query, opts), Self::Epub(d) => d.search(query, opts) }.unwrap_or_default();
        hits.into_iter().map(|h| format!("P.{} · {}", h.page, h.excerpt)).collect()
    }
}

/// 组装带首页光栅位图、全页逻辑边界表与批注叠加层的阅读器标签页视图。
fn build_reader_tab(paper: &PaperSnapshot, doc: &LoadedReaderDoc, tab_id: String, title: String, kind: &str) -> ReaderTabView {
    let page_bitmap = render_doc_cpui_bitmap(doc, 0, 100);
    let (mut page_bitmaps, mut page_bitmap_lru) = (BTreeMap::new(), Vec::new());
    if let Some(bmp) = page_bitmap.clone() { page_bitmaps.insert(0, bmp); page_bitmap_lru.push(0); }
    let page_bounds_list = doc.all_page_bounds();
    let page_bounds = page_bounds_list.first().copied().unwrap_or_else(|| doc.page_bounds(0));
    ReaderTabView {
        id: tab_id, paper_id: paper.id.clone(), title, kind: kind.to_owned(),
        page_index: 0, page_count: doc.page_count().max(1), page_bounds, page_bounds_list,
        page_text: doc.page_text(0), bitmap_mode: page_bitmap.is_some(), page_bitmap,
        page_bitmaps, page_bitmap_lru, page_bitmap_zoom: 100,
        second_page_bitmap: None, pdfium_notice: doc.missing_pdfium_notice(), zoom_pct: 100, zoom_dirty_at: None,
        render_dpr_x100: 150, viewport_w_px: 0, viewport_h_px: 0, viewport_origin: [0.0, 0.0], scroll_y: 0.0,
        pending_scroll_to_page: None, fit_width_applied: false, rotation_deg: 0,
        paper_theme: ReaderPaperTheme::Original, spread_two_page: false,
        is_scanned_no_text: detect_scanned_no_text(doc), ocr_banner_dismissed: false,
        tool_mode: ReaderToolMode::TextSelect, drag_page_index: None, drag_anchor_norm: None, drag_current_norm: None,
        selection_page_index: 0, selection_rects: Vec::new(), search_hit_rects: Vec::new(),
        page_ann_overlays: project_page_ann_overlays(paper, 0), page_ann_overlays_map: project_all_page_ann_overlays(paper),
        popover: ReaderPopoverState::default(), page_jump_input: "1".into(),
        outline: doc.outline_titles(), search_query: String::new(), search_hits: Vec::new(),
        excerpt_text: String::new(), excerpt_comment: String::new(), annot_kind: "highlight".into(),
        annot_color_hex: 0xffd400, write_back_pdf: false, vlm_result: String::new(), vlm_status: String::new(),
        translator_provider_label: String::new(), auto_translate: false, settings_synced: false,
        translate_target_lang: "zh-CN".into(), translate_api_key: String::new(),
        translate_result: String::new(), translate_status: String::new(),
        ocr_running: false, ocr_progress_pct: 0, ocr_status: String::new(),
        annotations: project_paper_annotations(paper),
    }
}

/// 严格打开磁盘真实 PDF/EPUB 文件到阅读标签页（绝不回退伪造样本文档）。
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
    let tab = build_reader_tab(paper, &doc, tab_id.to_owned(), title.to_owned(), kind);
    Ok((doc, tab))
}

/// 仅用于合成演示/烟测模式：构建 2 页样本文档标签页。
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
    let tab = build_reader_tab(paper, &doc, tab_id.to_owned(), title.to_owned(), "PDF");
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

/// 生成单篇文献的四套学术引文预览（APA / GB/T 7714 / MLA / BibTeX）。
pub fn build_citation_previews(paper: &PaperSnapshot) -> Vec<(String, CitationStyle, String)> {
    vec![
        ("GB/T 7714-2015".into(), CitationStyle::Gbt7714, format_citation(paper, CitationStyle::Gbt7714)),
        ("APA 7th".into(), CitationStyle::Apa, format_citation(paper, CitationStyle::Apa)),
        ("MLA 9th".into(), CitationStyle::Mla, format_citation(paper, CitationStyle::Mla)),
        ("BibTeX".into(), CitationStyle::Bibtex, format_citation(paper, CitationStyle::Bibtex)),
    ]
}

/// 按指定引文样式格式化单篇文献。
pub fn format_citation(p: &PaperSnapshot, style: CitationStyle) -> String {
    let authors = if p.authors.is_empty() { "Anonymous".to_owned() } else { p.authors.join(", ") };
    let yr = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    match style {
        CitationStyle::Gbt7714 => format_gbt7714(p),
        CitationStyle::Apa => format!("{authors} ({yr}). {}. {}.{}", p.title, p.venue, if p.doi.is_empty() { String::new() } else { format!(" https://doi.org/{}", p.doi) }),
        CitationStyle::Mla => format!("{authors}. \"{}\". {}, {yr}.", p.title, p.venue),
        CitationStyle::Bibtex => export_bibtex(std::slice::from_ref(p)),
    }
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

/// 初始化可写全文检索存储（不长持 `litboard.sqlite` 句柄，避免阻塞 Windows 备份恢复）。
pub fn init_fulltext_store(library_dir: Option<&Path>, ws: &WorkspaceSnapshot) -> Option<FulltextStore> {
    let store = FulltextStore::open_in_memory().ok()?;
    if let Some(dir) = library_dir && copy_existing_sqlite_fulltext(&dir.join("litboard.sqlite"), &store) > 0 { return Some(store); }
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()).take(200) {
        let _ = store.put(&FulltextEntry { paper_id: p.id.as_str().to_owned(), attachment_id: format!("att_{}", p.id.as_str()), fingerprint: p.key.clone(), method: "extract".into(), pages: vec![format!("{} {} {} {}", p.title, p.abstract_text, p.notes, p.venue)], updated_at: p.updated_at });
    }
    Some(store)
}

/// 短暂只读打开 `litboard.sqlite` 载入已有 `pdf_text` 记录后立即释放文件锁。
fn copy_existing_sqlite_fulltext(sqlite: &Path, dst: &FulltextStore) -> usize {
    if !sqlite.exists() { return 0; }
    let Ok(conn) = Connection::open_with_flags(sqlite, OpenFlags::SQLITE_OPEN_READ_ONLY) else { return 0 };
    let src = FulltextStore::from_connection(conn, true);
    let Ok(mut stmt) = src.connection().prepare("SELECT paper_id, attachment_id FROM pdf_text") else { return 0 };
    let pairs: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))).ok().map(|rows| rows.flatten().collect()).unwrap_or_default();
    pairs.into_iter().filter(|(pid, aid)| src.get(pid, aid, false).ok().flatten().is_some_and(|rec| dst.put(&FulltextEntry { paper_id: rec.paper_id, attachment_id: rec.attachment_id, fingerprint: rec.fingerprint, method: rec.method, pages: rec.pages, updated_at: 0 }).is_ok())).count()
}

/// 通过 `litboard-search` 执行全文检索，返回命中论文 ID 集合与状态文案。
pub fn run_fulltext_search(store: &FulltextStore, query: &str) -> (HashSet<String>, String) {
    if query.trim().is_empty() { return (HashSet::new(), "请输入正文关键词".into()); }
    match store.search(query, FulltextSearchOptions::default()) {
        Ok(res) => { let ids: HashSet<String> = res.hits.iter().map(|h| h.paper_id.clone()).collect(); let s = format!("全文命中 {} 篇", ids.len()); (ids, s) }
        Err(_) => (HashSet::new(), "全文索引未就绪".into()),
    }
}

/// 从真实 `SessionStore` 同步 AI 助手面板的会话列表与消息流。
pub fn sync_agent_panel(store: &SessionStore, mode: PermissionMode, active_id: Option<&str>) -> AgentPanelState {
    let mut sessions = store.list().unwrap_or_default();
    if sessions.is_empty() && store.create("学术文献调研会话", "gpt-4o-mini").is_ok() { sessions = store.list().unwrap_or_default(); }
    let chosen_id = active_id.filter(|id| sessions.iter().any(|s| s.id == *id)).map(str::to_owned).or_else(|| sessions.first().map(|s| s.id.clone()));
    let doc_opt = chosen_id.as_deref().and_then(|id| store.read(id).ok());
    let saved_attachment_count = doc_opt.as_ref().map_or(0, |d| d.attachments.len());
    let messages = doc_opt.map(project_agent_messages).unwrap_or_default();
    AgentPanelState {
        sessions: sessions.into_iter().map(|s| AgentSessionSummaryView { id: s.id, title: s.title, msg_count: s.msg_count, updated_at: s.updated_at }).collect(),
        active_session_id: chosen_id, messages, saved_attachment_count, permission_mode: permission_mode_label(mode).to_owned(), ..AgentPanelState::default()
    }
}

/// 将 `SessionDocument` 消息转为 UI 消息气泡列表（合并同轮连续工具调用与最终回复）。
fn project_agent_messages(doc: SessionDocument) -> Vec<AgentMessageView> {
    let mut summaries = std::collections::HashMap::new();
    for m in &doc.messages { if m.role == "tool" && let Some(cid) = &m.tool_call_id { summaries.insert(cid.clone(), m.content.chars().take(160).collect::<String>()); } }
    let mut out: Vec<AgentMessageView> = Vec::new();
    for m in doc.messages.into_iter().filter(|m| m.role != "tool" && m.role != "system") {
        let calls: Vec<AgentToolCallView> = m.tool_calls.into_iter().map(|c| AgentToolCallView { summary: summaries.remove(&c.id).unwrap_or_else(|| "已完成".into()), id: c.id, name: c.function.name, args: c.function.arguments, finished: true }).collect();
        if m.role == "assistant" && let Some(prev) = out.last_mut().filter(|p| p.role == "assistant") {
            prev.tool_calls.extend(calls);
            if let Some(r) = m.reasoning { prev.reasoning = Some(prev.reasoning.take().map_or(r.clone(), |a| format!("{a}\n{r}"))); }
            if !m.content.is_empty() { prev.content = if prev.content.is_empty() { m.content } else { format!("{}\n\n{}", prev.content, m.content) }; }
        } else { out.push(AgentMessageView { role: m.role, content: m.content, reasoning: m.reasoning, tool_calls: calls }); }
    }
    out
}

/// 返回权限模式中文标签。
pub fn permission_mode_label(mode: PermissionMode) -> &'static str { match mode { PermissionMode::Auto => "权限：自动批准", PermissionMode::Ask => "权限：询问确认", PermissionMode::Full => "权限：完全访问" } }

/// 循环切换三档权限模式。
pub fn next_permission_mode(mode: PermissionMode) -> PermissionMode { match mode { PermissionMode::Auto => PermissionMode::Ask, PermissionMode::Ask => PermissionMode::Full, PermissionMode::Full => PermissionMode::Auto } }

/// 生成待发送多模态附件的 UI 展示胶囊（识别图片、文本、PDF 与大小）。
pub fn describe_agent_attachment(path: &Path) -> AgentAttachmentChipView {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
    let kind = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() { "png" | "jpg" | "jpeg" | "webp" | "gif" => "图片", "txt" | "md" | "json" | "csv" => "文本", "pdf" => "PDF", _ => "文件" }.to_owned();
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    AgentAttachmentChipView { name, kind, size_label: if bytes >= 1024 { format!("{} KB", bytes / 1024) } else { format!("{bytes} B") } }
}

/// 将图片或 TXT/MD/PDF 多模态附件落盘到 `SessionStore/附件/` 并返回可读摘要行。
pub fn persist_agent_file(store: &SessionStore, session_id: &str, path: &Path) -> Option<String> {
    let (bytes, name) = (std::fs::read(path).ok()?, path.file_name().and_then(|n| n.to_str()).unwrap_or("attachment.bin"));
    let (mime, label) = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => ("image/png", "图片"), "jpg" | "jpeg" => ("image/jpeg", "图片"), "webp" => ("image/webp", "图片"),
        "txt" => ("text/plain", "文本"), "md" => ("text/markdown", "Markdown"), "pdf" => ("application/pdf", "PDF"), _ => ("application/octet-stream", "文件"),
    };
    let att = store.save_attachment(session_id, name, &bytes, mime, label).ok()?;
    Some(format!("- `[{label}]` **{}** (`{} B`)", att.name, att.size))
}
