//! 阅读器整篇批注汇总笔记、纯 Rust OOXML `.docx` 导出与外部打开/页面渲染辅助。

use crate::actions_library::now_millis;
use crate::reader_services::{detect_scanned_no_text, load_readpos, project_page_ann_overlays, render_doc_styled_bitmap_dpr, save_readpos};
use crate::settings_ops_extra::open_path_with_system;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{AnnotationSnapshot, NoteSnapshot, PaperSnapshot, normalize_workspace};
use litboard_types::PaperId;
use rusqlite::{Connection, params};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// 可注入的外部文件打开回调类型（供无头测试拦截系统拉起）。
pub type ExternalOpenHook = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const DOC_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#;

impl AppState {
    /// 注入外部打开文件钩子（供无头测试捕获路径而不弹出系统阅读器）。
    pub fn set_external_open_hook(&mut self, hook: ExternalOpenHook) {
        self.external_open_hook = Some(hook);
    }

    /// 打开阅读标签页后检测扫描件状态、恢复阅读进度并更新 `last_read_at`。
    pub(crate) fn on_reader_opened(&mut self, pid: &PaperId) {
        let Some(tab_id) = self.view.reader_tabs.iter().find(|t| &t.paper_id == pid).map(|t| t.id.clone()) else { return };
        let is_scanned = self.open_docs.get(&tab_id).is_some_and(detect_scanned_no_text);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.is_scanned_no_text = is_scanned;
        }
        self.restore_readpos_and_touch_recent(&tab_id);
    }

    /// 首次打开或同步阅读页时恢复保存页码/缩放并刷新 `last_read_at` 供「最近阅读」排序。
    pub(crate) fn restore_readpos_and_touch_recent(&mut self, tab_id: &str) {
        let Some((paper_id, cur_page, page_count)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.paper_id.clone(), t.page_index, t.page_count.max(1)))
        else { return };
        self.touch_paper_last_read(&paper_id);
        if cur_page == 0
            && let Some(saved) = load_readpos(self.library_dir.as_deref(), &self.memory_readpos, &paper_id)
        {
            let target_idx = saved.page.min(page_count.saturating_sub(1));
            let zoom = saved.zoom.clamp(50, 300);
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                (tab.page_index, tab.page_jump_input, tab.zoom_pct, tab.fit_width_applied) = (target_idx, (target_idx + 1).to_string(), zoom, true);
            }
            self.refresh_reader_tab_visuals(tab_id);
        }
    }

    /// 翻页或缩放后刷新当前页/双页位图并写入 `readpos:<paper_id>` 进度。
    pub(crate) fn after_reader_page_changed(&mut self, tab_id: &str) {
        self.refresh_reader_tab_visuals(tab_id);
        self.persist_reader_position(tab_id);
    }

    /// 按当前页码、缩放、显示器倍率、旋转角度、底色主题与双页开关重绘高清位图与叠加层。
    pub(crate) fn refresh_reader_tab_visuals(&mut self, tab_id: &str) {
        let Some((paper_id, idx, zoom, dpr, rot, theme, spread, query)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.paper_id.clone(), t.page_index, t.zoom_pct, t.render_dpr_x100, t.rotation_deg, t.paper_theme, t.spread_two_page, t.search_query.clone()))
        else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let (bounds, text, hit_rects) = (doc.page_bounds(idx), doc.page_text(idx), doc.search_page_rects(idx, &query));
        let bmp1 = render_doc_styled_bitmap_dpr(doc, idx, zoom, dpr, rot, theme);
        let bmp2 = (spread && idx + 1 < doc.page_count()).then(|| render_doc_styled_bitmap_dpr(doc, idx + 1, zoom, dpr, rot, theme)).flatten();
        let overlays = self.workspace_ref().papers.iter().find(|p| p.id == paper_id)
            .map(|p| project_page_ann_overlays(p, idx)).unwrap_or_default();
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (tab.page_bounds, tab.page_text, tab.page_bitmap, tab.second_page_bitmap) = (bounds, text, bmp1, bmp2);
            (tab.search_hit_rects, tab.page_ann_overlays) = (hit_rects, overlays);
            tab.selection_rects.clear();
        }
    }

    /// 将当前阅读标签页的页码与缩放持久化至 `litboard.sqlite` `settings` 表。
    pub(crate) fn persist_reader_position(&mut self, tab_id: &str) {
        let Some((paper_id, page, zoom)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id).map(|t| (t.paper_id.clone(), t.page_index, t.zoom_pct))
        else { return };
        save_readpos(self.library_dir.as_deref(), &mut self.memory_readpos, &paper_id, page, zoom, now_millis());
        self.touch_paper_last_read(&paper_id);
    }

    /// 更新指定文献的 `last_read_at`（60 秒内已记录则跳过冗余落盘，同步直写 SQLite）。
    fn touch_paper_last_read(&mut self, pid: &PaperId) {
        let Some(mut paper) = self.find_paper_clone(pid) else { return };
        let now = now_millis();
        if paper.last_read_at.is_some_and(|prev| now.saturating_sub(prev) < 60_000) { return; }
        paper.last_read_at = Some(now);
        self.upsert_paper_and_persist(paper);
        persist_last_read_at_sqlite(self.library_dir.as_deref(), pid, now);
    }

    /// 使用系统默认外部程序打开当前标签页对应的本地 PDF/EPUB 文件。
    pub(crate) fn reader_open_external(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        let Some(disk_path) = self.resolve_reader_disk_path(tab_id) else {
            fx.toast = Some("当前文档为内存预览副本，暂无本地磁盘文件可外部打开".into());
            return;
        };
        let res = match &self.external_open_hook {
            Some(hook) => hook(&disk_path),
            None => open_path_with_system(&disk_path),
        };
        fx.toast = Some(match res {
            Ok(()) => format!("已通过外部程序打开：{}", disk_path.display()),
            Err(err) => err,
        });
    }

    /// 解析已打开标签页对应的本地磁盘文件路径（内存合成 PDF 返回 `None`）。
    fn resolve_reader_disk_path(&self, tab_id: &str) -> Option<PathBuf> {
        match self.open_docs.get(tab_id)? {
            LoadedReaderDoc::Pdf(_, Some(p)) if p.is_file() => Some(p.clone()),
            LoadedReaderDoc::Pdf(_, _) => None,
            LoadedReaderDoc::Epub(_) => {
                let pid = self.view.reader_tabs.iter().find(|t| t.id == tab_id)?.paper_id.clone();
                let paper = self.workspace_ref().papers.iter().find(|p| p.id == pid)?;
                paper.attachments.iter().map(|a| PathBuf::from(&a.path)).find(|p| p.is_file())
            }
        }
    }

    /// 将当前文献全部批注按页排序汇总生成或更新独立 Markdown 笔记（支持撤销）。
    pub(crate) fn reader_all_annotations_to_note(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        let Some(pid) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.paper_id.clone()) else { return };
        let Some(paper) = self.find_paper_clone(&pid) else { return };
        if paper.pdf_annotations.is_empty() {
            fx.toast = Some("当前文献暂无批注可汇总".into());
            return;
        }
        let target_title = format!("批注汇总 · {}", paper.title);
        let content = format_annotations_markdown(&paper);
        let now = now_millis();
        let existing = self.workspace_ref().notes.iter()
            .find(|n| n.deleted_at.is_none() && n.paper_id == pid.as_str() && n.title == target_title)
            .cloned();
        let note = match existing {
            Some(mut old) => { old.content = content; old.updated_at = now; old }
            None => NoteSnapshot {
                id: format!("note_annsum_{now}_{}", self.next_seq()),
                paper_id: pid.as_str().to_owned(), source_library_id: None, zotero_key: None,
                title: target_title.clone(), content, format: "markdown".into(),
                source_markdown: None, source_html: None, source_meta: None, assets: None,
                created_at: now, updated_at: now, deleted_at: None,
            },
        };
        self.persist_note_undoable(note);
        fx.toast = Some(format!("已汇总 {} 条批注至笔记「{target_title}」", paper.pdf_annotations.len()));
    }

    /// 以可撤销方式写入单条笔记至 SQLite 或内存工作区并刷新投影。
    fn persist_note_undoable(&mut self, note: NoteSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.notes.iter_mut().find(|n| n.id == note.id) { *slot = note; }
            else { self.memory_ws.notes.push(note); }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
    }

    /// 将当前标签页文献的阅读笔记与全部批注导出为纯 Rust OOXML `.docx` 文档。
    pub(crate) fn reader_export_note_docx(&mut self, tab_id: &str, path: &str, fx: &mut DispatchEffects) {
        let Some(pid) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.paper_id.clone()) else { return };
        let ws = self.workspace_ref();
        let Some(paper) = ws.papers.iter().find(|p| p.id == pid) else { return };
        let notes: Vec<&NoteSnapshot> = ws.notes.iter().filter(|n| n.deleted_at.is_none() && n.paper_id == pid.as_str()).collect();
        match write_reading_note_docx(Path::new(path), paper, &notes) {
            Ok(n) => fx.toast = Some(format!("已导出阅读笔记与批注 Word（共 {n} 项）：{path}")),
            Err(err) => fx.toast = Some(format!("导出 Word 失败：{err}")),
        }
    }
}

/// 将单篇文献的全部批注按页码排序并格式化为 Markdown 引用块与评论列表。
pub fn format_annotations_markdown(paper: &PaperSnapshot) -> String {
    let mut anns: Vec<&AnnotationSnapshot> = paper.pdf_annotations.iter().collect();
    anns.sort_by_key(|a| (a.position.page_index.unwrap_or(0), a.created_at));
    let mut out = format!("# 批注汇总 · {}\n\n", paper.title);
    for ann in anns {
        let page = ann.position.page_index.map(|i| format!("P.{}", i + 1)).unwrap_or_else(|| "EPUB".into());
        out.push_str(&format!("> \"{}\" *({page} · {})*\n", ann.text.trim(), ann.kind));
        if !ann.comment.trim().is_empty() { out.push_str(&format!("- {}\n", ann.comment.trim())); }
        out.push('\n');
    }
    out
}

/// 构建单篇文献阅读笔记与批注汇总的纯 Rust OOXML `.docx` 字节流。
pub fn build_reading_note_docx_bytes(paper: &PaperSnapshot, notes: &[&NoteSnapshot]) -> Result<Vec<u8>, String> {
    let doc_xml = build_note_document_xml(paper, notes);
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in [
        ("[Content_Types].xml", CONTENT_TYPES_XML.as_bytes()),
        ("_rels/.rels", ROOT_RELS_XML.as_bytes()),
        ("word/_rels/document.xml.rels", DOC_RELS_XML.as_bytes()),
        ("word/document.xml", doc_xml.as_bytes()),
    ] {
        zip.start_file(name, opts).map_err(|e| format!("创建 ZIP 项 {name} 失败：{e}"))?;
        zip.write_all(data).map_err(|e| format!("写入 ZIP 项 {name} 失败：{e}"))?;
    }
    zip.finish().map_err(|e| format!("封装 .docx 失败：{e}"))?;
    Ok(cursor.into_inner())
}

/// 将单篇文献的阅读笔记与批注导出为 `.docx` 文件并返回导出项数。
pub fn write_reading_note_docx(path: &Path, paper: &PaperSnapshot, notes: &[&NoteSnapshot]) -> Result<usize, String> {
    let bytes = build_reading_note_docx_bytes(paper, notes)?;
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    fs::write(path, bytes).map_err(|e| format!("写入 .docx 文件失败：{e}"))?;
    Ok(notes.len() + paper.pdf_annotations.len())
}

/// 生成包含文献标题、引文头、阅读笔记段落与全部批注摘录的 `word/document.xml`。
fn build_note_document_xml(paper: &PaperSnapshot, notes: &[&NoteSnapshot]) -> String {
    let mut body = format!("{}{}", heading_paragraph(&paper.title, 32), plain_paragraph(&format_citation_header(paper)));
    body.push_str(&heading_paragraph("阅读笔记", 26));
    if !paper.notes.trim().is_empty() {
        for line in paper.notes.lines() { body.push_str(&plain_paragraph(line)); }
    }
    for note in notes {
        body.push_str(&heading_paragraph(&note.title, 24));
        for line in note.content.lines() { body.push_str(&plain_paragraph(line)); }
    }
    body.push_str(&heading_paragraph("批注摘录", 26));
    let mut anns: Vec<&AnnotationSnapshot> = paper.pdf_annotations.iter().collect();
    anns.sort_by_key(|a| (a.position.page_index.unwrap_or(0), a.created_at));
    for ann in anns {
        let page = ann.position.page_index.map(|i| format!("P.{}", i + 1)).unwrap_or_else(|| "EPUB".into());
        body.push_str(&plain_paragraph(&format!("「{}」 ({page} · {})", ann.text.trim(), ann.kind)));
        if !ann.comment.trim().is_empty() { body.push_str(&plain_paragraph(&format!("批注：{}", ann.comment.trim()))); }
    }
    format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#)
}

/// 组装作者、年份、期刊与 DOI 引文头文本。
fn format_citation_header(paper: &PaperSnapshot) -> String {
    let authors = if paper.authors.is_empty() { "佚名".to_owned() } else { paper.authors.join(", ") };
    let year = paper.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    let mut parts = vec![authors, year];
    if !paper.venue.trim().is_empty() { parts.push(paper.venue.trim().to_owned()); }
    if !paper.doi.trim().is_empty() { parts.push(format!("DOI: {}", paper.doi.trim())); }
    parts.join(" · ")
}

/// 生成加粗标题段落 XML。
fn heading_paragraph(text: &str, sz: u16) -> String {
    format!(r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="{sz}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, xml_escape(text))
}

/// 生成普通正文段落 XML。
fn plain_paragraph(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#, xml_escape(text))
}

/// 执行 OOXML 文本实体转义。
fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"), '\'' => out.push_str("&apos;"), other => out.push(other),
        }
    }
    out
}

/// 直接将 `lastReadAt` 写入 `<library_dir>/litboard.sqlite` 的 `papers.data`（规避内容签名忽略）。
fn persist_last_read_at_sqlite(library_dir: Option<&Path>, paper_id: &PaperId, at: i64) {
    let Some(dir) = library_dir else { return };
    let sqlite = dir.join("litboard.sqlite");
    let Ok(conn) = Connection::open(&sqlite) else { return };
    let Ok(raw) = conn.query_row("SELECT data FROM papers WHERE id = ?1", [paper_id.as_str()], |r| r.get::<_, String>(0)) else { return };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) else { return };
    if let Some(obj) = val.as_object_mut() {
        obj.insert("lastReadAt".into(), serde_json::Value::from(at));
    }
    if let Ok(updated) = serde_json::to_string(&val) {
        let _ = conn.execute("UPDATE papers SET data = ?1 WHERE id = ?2", params![updated, paper_id.as_str()]);
    }
}
