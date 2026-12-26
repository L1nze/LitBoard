//! 附件阅读进度与旧版位置兼容。

use crate::actions_library::now_millis;
use crate::state::AppState;
use crate::tools_bridge::LoadedReaderDoc;
use crate::epub_ops::navigation;
use litboard_protocol::TextAnchorSnapshot;
use litboard_reader_core::TextAnchor;
use litboard_types::PaperId;
use litboard_ui::ReaderTabView;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[path = "reader_pdf_position.rs"]
pub(crate) mod pdf;

/// 进度在应用内部统一为零基。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedReadPos {
    /// 页码或章节序号。
    pub page: usize,
    /// 缩放百分比。
    pub zoom: u16,
    /// EPUB 位置。
    pub cfi: String,
    /// 电子书段落文本锚回退。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_anchor: Option<TextAnchorSnapshot>,
    /// 最后更新时间。
    pub updated_at: i64,
    /// EPUB 正文字号。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
    /// EPUB 主题（兼容旧版 light/sepia/dark）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// 旧版单页或双页布局。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// PDF 顺时针旋转角度。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i32>,
    /// PDF 纵向滚动偏移。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_top: Option<f32>,
    /// 偏移来自 Electron 纸面尺寸。
    #[serde(skip)]
    pub legacy_pdf_scroll: bool,
}

/// 旧版文献进度键。
pub fn readpos_key(paper_id: &PaperId) -> String { format!("readpos:{}", paper_id.as_str()) }

/// 与桌面版共用附件进度键。
fn tab_key(tab: &ReaderTabView) -> String {
    let prefix = if tab.kind == "EPUB" { "readpos:epub" } else { "readpos" };
    format!("{prefix}:{}:{}", tab.paper_id.as_str(), tab.attachment_id)
}

/// 解析阅读进度并兼容旧版比例与页码。
fn parse_readpos_value(json: serde_json::Value) -> Option<SavedReadPos> {
    let mut saved: SavedReadPos = serde_json::from_value(json.clone()).ok()?;
    if let Some(scale) = json.get("scale").and_then(|n| n.as_f64()) {
        saved.legacy_pdf_scroll = json.get("zoom").is_none();
        saved.page = saved.page.saturating_sub(1);
        saved.zoom = (scale * 100.0).round() as u16;
    }
    if saved.zoom == 0 { saved.zoom = 100; }
    Some(saved)
}

/// 序列化阅读进度，PDF 兼容旧版字段。
fn serialize_readpos_value(pos: &SavedReadPos, pdf: bool) -> Result<serde_json::Value, String> {
    let mut value = serde_json::to_value(pos).map_err(|error| error.to_string())?;
    if pdf {
        value["page"] = pos.page.saturating_add(1).into();
        value["scale"] = (f64::from(pos.zoom) / 100.0).into();
    }
    Ok(value)
}

/// 读取指定键并转换旧版比例与页码。
fn read_key(dir: Option<&Path>, memory: &HashMap<String, SavedReadPos>, key: &str) -> Option<SavedReadPos> {
    if let Some(pos) = memory.get(key) { return Some(pos.clone()); }
    let conn = Connection::open_with_flags(dir?.join("litboard.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let raw: String = conn.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).ok()?;
    parse_readpos_value(serde_json::from_str(&raw).ok()?)
}

/// 读取旧版文献进度。
pub fn load_readpos(dir: Option<&Path>, memory: &HashMap<String, SavedReadPos>, paper: &PaperId) -> Option<SavedReadPos> {
    read_key(dir, memory, &readpos_key(paper))
}

/// 写入内存并同步主库设置表。
fn write_key(
    dir: Option<&Path>, memory: &mut HashMap<String, SavedReadPos>, key: String, pos: SavedReadPos, pdf: bool,
) -> Result<(), String> {
    memory.insert(key.clone(), pos.clone());
    let Some(dir) = dir else { return Ok(()) };
    let conn = Connection::open_with_flags(dir.join("litboard.sqlite"), OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|error| error.to_string())?;
    let value = serialize_readpos_value(&pos, pdf)?;
    conn.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value.to_string()])
        .map(|_| ()).map_err(|error| error.to_string())
}

/// 兼容旧版文献进度写入接口。
pub fn save_readpos(dir: Option<&Path>, memory: &mut HashMap<String, SavedReadPos>, paper: &PaperId, page: usize, zoom: u16, updated_at: i64) {
    let pos = SavedReadPos { page, zoom: zoom.clamp(50, 300), updated_at, ..Default::default() };
    let _ = write_key(dir, memory, readpos_key(paper), pos, false);
}

impl AppState {
    /// 读取指定键并优先复用主库连接。
    fn read_tab_key(&self, key: &str) -> Option<SavedReadPos> {
        if let Some(pos) = self.memory_readpos.get(key) { return Some(pos.clone()); }
        if let Some(svc) = &self.library {
            return svc.get_read_position(key).ok().flatten().and_then(parse_readpos_value);
        }
        read_key(self.library_dir.as_deref(), &self.memory_readpos, key)
    }

    /// 写入内存并优先复用主库连接落盘。
    fn write_tab_key(&mut self, key: String, pos: SavedReadPos, pdf: bool) -> Result<(), String> {
        if let Some(svc) = &self.library {
            self.memory_readpos.insert(key.clone(), pos.clone());
            let value = serialize_readpos_value(&pos, pdf)?;
            return svc.set_read_position(&key, &value).map_err(|error| error.to_string());
        }
        write_key(self.library_dir.as_deref(), &mut self.memory_readpos, key, pos, pdf)
    }

    /// 优先恢复附件进度，缺失时读旧键。
    pub(crate) fn tab_position(&self, tab: &ReaderTabView) -> Option<SavedReadPos> {
        self.read_tab_key(&tab_key(tab)).or_else(|| {
            (tab.kind == "PDF").then(|| self.read_tab_key(&readpos_key(&tab.paper_id))).flatten()
        })
    }

    /// 保存当前附件的页码、缩放与锚点。
    pub(crate) fn save_tab_position(&mut self, tab_id: &str) {
        let _ = self.save_tab_position_checked(tab_id);
    }

    /// 保存阅读位置并报告关闭时的写入错误。
    pub(crate) fn save_tab_position_checked(&mut self, tab_id: &str) -> Result<(), String> {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return Ok(()) };
        let (key, pdf, title) = (tab_key(tab), tab.kind == "PDF", tab.title.clone());
        let mut pos = SavedReadPos { page: tab.page_index, zoom: tab.zoom_pct, updated_at: now_millis(), ..Default::default() };
        if let Some(view) = self.view.reader_workbench.epub_views.get(tab_id) {
            pos.cfi.clone_from(&view.reading_cfi);
            if let Some(LoadedReaderDoc::Epub(doc)) = self.open_docs.get(tab_id) {
                pos.text_anchor = doc.chapters().get(view.chapter_index).and_then(|ch| navigation::reading_anchor(view, ch));
            }
            pos.font_size = Some(view.prefs.font_size);
            pos.theme = Some(match view.prefs.theme {
                litboard_ui::epub_reader::EpubTheme::Original => "light", litboard_ui::epub_reader::EpubTheme::Sepia => "sepia",
                litboard_ui::epub_reader::EpubTheme::Night => "dark",
            }.into());
        } else if pdf {
            if tab.page_count == 0 { return Ok(()); }
            pos.capture_pdf(tab);
        }
        self.write_tab_key(key, pos, pdf).map_err(|error| self.workspace_message(
            &format!("「{title}」的阅读位置保存失败。{error}"),
            &format!("Could not save the reading position for “{title}”. {error}"),
        ))
    }

    /// 跳转到电子书章节或 CFI。
    pub(crate) fn locate_epub(&mut self, tab_id: &str, page: usize, cfi: &str) {
        self.locate_epub_anchor(tab_id, page, cfi, None, false);
    }

    /// 按 CFI、文本锚和章节顺序定位。
    pub(crate) fn locate_epub_anchor(&mut self, tab_id: &str, page: usize, cfi: &str, anchor: Option<&TextAnchor>, precise: bool) -> bool {
        let Some(LoadedReaderDoc::Epub(doc)) = self.open_docs.get(tab_id) else { return false };
        let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) else { return false };
        if !navigation::navigate(doc, view, page, cfi, anchor, precise) { return false; }
        self.sync_epub_position(tab_id);
        true
    }

    /// 恢复旧版和当前电子书阅读偏好。
    pub(crate) fn restore_epub_prefs(&mut self, tab_id: &str, saved: &SavedReadPos) {
        let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) else { return };
        if let Some(size) = saved.font_size { view.prefs.set_font_size(size); }
        if let Some(theme) = saved.theme.as_deref() {
            use litboard_ui::epub_reader::EpubTheme;
            view.prefs.theme = match theme { "sepia" => EpubTheme::Sepia, "dark" | "night" => EpubTheme::Night, _ => EpubTheme::Original };
        }
    }

    /// 将独立章节状态映射到阅读标签页。
    pub(crate) fn sync_epub_position(&mut self, tab_id: &str) {
        let Some(view) = self.view.reader_workbench.epub_views.get(tab_id) else { return };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            t.page_index = view.chapter_index;
            t.page_jump_input = (t.page_index + 1).to_string();
            t.page_text = view.chapter_paragraphs.join("\n");
        }
    }
}
