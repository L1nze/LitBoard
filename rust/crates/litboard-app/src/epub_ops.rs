//! EPUB 专属后端服务：章节排版切片、跨章全书检索、CFI 批注落盘 SQLite 与可测朗读 TTS 控制器。

use crate::actions_library::now_millis;
use crate::reader_services::project_paper_annotations;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{AnnotationSnapshot, PaperSnapshot, normalize_paper};
use litboard_protocol::{AnnotationPositionSnapshot, TextAnchorSnapshot};
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::{EpubDocument, build_chapter_cfi, search_chapters};
use litboard_types::PaperId;
use litboard_ui::epub_reader::{
    EpubAction, EpubReaderViewState, EpubSearchHitView, EpubTocItemView, EpubViewPrefs,
};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// 可注入测试替身的纯 Rust 朗读后端接口。
pub trait TtsBackend: Send + Sync {
    #[doc = "以指定语速倍率（×10，8..=20）朗读单句。"] fn speak(&self, text: &str, rate_x10: u8) -> Result<(), String>;
    #[doc = "暂停当前朗读。"] fn pause(&self) -> Result<(), String>;
    #[doc = "恢复当前朗读。"] fn resume(&self) -> Result<(), String>;
    #[doc = "停止并清理朗读进程。"] fn stop(&self) -> Result<(), String>;
}

/// 基于 Windows PowerShell SAPI `System.Speech.Synthesis.SpeechSynthesizer` 的真实朗读后端。
#[derive(Default)]
pub struct WindowsSapiTtsBackend { active_child: Mutex<Option<Child>> }

impl WindowsSapiTtsBackend {
    /// 创建 Windows SAPI 朗读后端实例。
    pub fn new() -> Self { Self::default() }
    /// 终止上一次尚未结束的 PowerShell 朗读子进程。
    fn kill_child(&self) {
        if let Ok(mut slot) = self.active_child.lock() && let Some(mut c) = slot.take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

impl TtsBackend for WindowsSapiTtsBackend {
    fn speak(&self, text: &str, rate_x10: u8) -> Result<(), String> {
        self.kill_child();
        let sapi_rate = ((i32::from(rate_x10.clamp(8, 20)) - 10) * 5 / 10).clamp(-4, 6);
        let script = format!("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = {sapi_rate}; $s.Speak($env:LITBOARD_TTS_TEXT)");
        let child = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("LITBOARD_TTS_TEXT", text).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
            .map_err(|e| format!("启动 SAPI 朗读失败：{e}"))?;
        if let Ok(mut slot) = self.active_child.lock() { *slot = Some(child); }
        Ok(())
    }
    fn pause(&self) -> Result<(), String> { self.kill_child(); Ok(()) }
    fn resume(&self) -> Result<(), String> { Ok(()) }
    fn stop(&self) -> Result<(), String> { self.kill_child(); Ok(()) }
}

/// 朗读推进单句后的状态转换结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsAdvanceOutcome {
    #[doc = "仍在当前章节，进入下一句。"] NextSentence(usize),
    #[doc = "自动翻至下一非空章节。"] AdvancedChapter(usize),
    #[doc = "全书朗读完毕。"] BookFinished,
}

/// 纯 Rust 可测 EPUB 朗读控制器（语速 `0.8x..2.0x`、分句、暂停/继续/停止与自动翻章）。
pub struct EpubTtsController {
    backend: Arc<dyn TtsBackend>, sentences: Vec<String>, index: usize,
    chapter_index: usize, chapter_count: usize, playing: bool, paused: bool, rate_x10: u8,
}

impl EpubTtsController {
    /// 使用给定 `TtsBackend` 创建朗读控制器（默认 1.2x 语速）。
    pub fn new(backend: Arc<dyn TtsBackend>) -> Self {
        Self { backend, sentences: Vec::new(), index: 0, chapter_index: 0, chapter_count: 1, playing: false, paused: false, rate_x10: 12 }
    }
    /// 返回当前语速倍率（×10）。
    pub const fn rate_x10(&self) -> u8 { self.rate_x10 }
    /// 设置语速倍率（钳制至 `8..=20`，即 `0.8x..2.0x`）。
    pub fn set_rate_x10(&mut self, rate_x10: u8) { self.rate_x10 = rate_x10.clamp(8, 20); }
    /// 返回当前是否正在朗读会话中。
    pub const fn is_playing(&self) -> bool { self.playing }
    /// 返回当前是否处于暂停态。
    pub const fn is_paused(&self) -> bool { self.paused }

    /// 从指定章节正文切句并立即开始朗读首句。
    pub fn start_chapter(&mut self, chapter_index: usize, chapter_count: usize, text: &str) -> Result<(), String> {
        let sentences = split_tts_sentences(text);
        if sentences.is_empty() { return Err("本章没有可朗读的文本".into()); }
        (self.sentences, self.index, self.chapter_index, self.chapter_count) = (sentences, 0, chapter_index, chapter_count.max(1));
        (self.playing, self.paused) = (true, false);
        self.backend.speak(&self.sentences[0], self.rate_x10)
    }

    /// 切换暂停或恢复朗读（返回切换后的暂停状态）。
    pub fn toggle_pause(&mut self) -> Result<bool, String> {
        if !self.playing { return Ok(false); }
        if !self.paused { self.backend.pause()?; self.paused = true; } else {
            self.paused = false; self.backend.resume()?;
            if let Some(line) = self.sentences.get(self.index) { self.backend.speak(line, self.rate_x10)?; }
        }
        Ok(self.paused)
    }

    /// 停止朗读并清空句队列。
    pub fn stop(&mut self) {
        (self.playing, self.paused, self.index) = (false, false, 0);
        self.sentences.clear(); let _ = self.backend.stop();
    }

    /// 当前句播完后推进至下一句；本章播完时自动跳过最多 3 个空章并续播下一章。
    pub fn advance_next(&mut self, mut load_chapter: impl FnMut(usize) -> Option<String>) -> Result<TtsAdvanceOutcome, String> {
        if !self.playing || self.paused { return Ok(TtsAdvanceOutcome::BookFinished); }
        if self.index + 1 < self.sentences.len() {
            self.index += 1;
            self.backend.speak(&self.sentences[self.index], self.rate_x10)?;
            return Ok(TtsAdvanceOutcome::NextSentence(self.index));
        }
        for step in 1..=3 {
            let next_ch = self.chapter_index + step;
            if next_ch >= self.chapter_count { break; }
            if let Some(txt) = load_chapter(next_ch) && !split_tts_sentences(&txt).is_empty() {
                self.start_chapter(next_ch, self.chapter_count, &txt)?;
                return Ok(TtsAdvanceOutcome::AdvancedChapter(next_ch));
            }
        }
        self.stop();
        Ok(TtsAdvanceOutcome::BookFinished)
    }

    /// 将当前朗读状态同步至 `EpubReaderViewState` 供 UI 朗读控制条渲染。
    pub fn sync_to_view(&self, view: &mut EpubReaderViewState) {
        view.prefs.set_tts_rate_x10(self.rate_x10);
        (view.tts_playing, view.tts_paused) = (self.playing, self.paused);
        (view.tts_sentence_index, view.tts_sentence_total) = (self.index, self.sentences.len());
        view.tts_current_sentence = self.sentences.get(self.index).cloned().unwrap_or_default();
    }
}

/// 按中英文句末标点与换行拆分朗读句子列表（忽略单字噪声）。
pub fn split_tts_sentences(text: &str) -> Vec<String> {
    let (mut out, mut buf) = (Vec::new(), String::new());
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' { push_sentence_if_valid(&mut out, &mut buf); continue; }
        buf.push(ch);
        if matches!(ch, '。' | '！' | '？' | '.' | '!' | '?') { push_sentence_if_valid(&mut out, &mut buf); }
    }
    push_sentence_if_valid(&mut out, &mut buf);
    out
}

/// 将非空且长度大于 1 字符的句子缓冲区推入结果集并重置。
fn push_sentence_if_valid(out: &mut Vec<String>, buf: &mut String) {
    let trimmed = buf.trim();
    if trimmed.chars().count() > 1 { out.push(trimmed.to_owned()); }
    buf.clear();
}

/// 基于 `EpubDocument` 与领域文献快照构造初始 `EpubReaderViewState`。
pub fn build_epub_view_state(doc: &EpubDocument, paper: &PaperSnapshot, tab_id: &str) -> EpubReaderViewState {
    let mut view = EpubReaderViewState {
        tab_id: tab_id.to_owned(), paper_id: paper.id.clone(), title: if doc.title().is_empty() { paper.title.clone() } else { doc.title().to_owned() },
        chapter_index: 0, chapter_count: doc.chapters().len().max(1), chapter_title: String::new(), chapter_paragraphs: Vec::new(),
        toc_items: extract_toc_items(doc), prefs: EpubViewPrefs::default(), search_query: String::new(), search_matches: Vec::new(), match_index: 0,
        selected_para_idx: None, selected_text: String::new(), selected_cfi: String::new(), popover_open: false, popover_color_hex: 0xffd400, popover_comment: String::new(),
        annotations: project_paper_annotations(paper), tts_playing: false, tts_paused: false, tts_sentence_index: 0, tts_sentence_total: 0, tts_current_sentence: String::new(),
    };
    epub_load_chapter(doc, &mut view, 0);
    view
}

/// 抽取 EPUB 目录条目（大纲为空时自动回退章节序号）。
fn extract_toc_items(doc: &EpubDocument) -> Vec<EpubTocItemView> {
    let (outline, max_idx) = (doc.outline().unwrap_or_default(), doc.chapters().len().saturating_sub(1));
    if !outline.is_empty() {
        return outline.into_iter().enumerate().map(|(i, n)| EpubTocItemView { title: n.title, chapter_index: n.page.unwrap_or(i).min(max_idx) }).collect();
    }
    doc.chapters().iter().enumerate().map(|(i, c)| EpubTocItemView { title: if c.id.is_empty() { format!("第 {} 章", i + 1) } else { format!("第 {} 章 · {}", i + 1, c.id) }, chapter_index: i }).collect()
}

/// 载入指定 0 基章节的正文段落并更新标题与进度状态。
pub fn epub_load_chapter(doc: &EpubDocument, view: &mut EpubReaderViewState, chapter_idx: usize) {
    let clamped = chapter_idx.min(doc.chapters().len().saturating_sub(1));
    view.chapter_index = clamped;
    view.chapter_title = view.toc_items.iter().find(|t| t.chapter_index == clamped)
        .map(|t| t.title.clone()).unwrap_or_else(|| format!("第 {} 章", clamped + 1));
    let plain = doc.chapters().get(clamped).map(|c| c.plain_text.as_str()).unwrap_or("");
    view.chapter_paragraphs = split_chapter_paragraphs(plain);
    (view.selected_para_idx, view.popover_open) = (None, false);
}

/// 将章节纯文本拆分为可读段落列表（优先按换行，单行长文按句组切段）。
fn split_chapter_paragraphs(plain: &str) -> Vec<String> {
    let by_line: Vec<String> = plain.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    if by_line.len() > 1 { return by_line; }
    let trimmed = plain.trim();
    if trimmed.is_empty() { return vec!["（本章暂无可提取文本）".into()]; }
    let sents = split_tts_sentences(trimmed);
    if sents.len() <= 2 { vec![trimmed.to_owned()] } else { sents.chunks(2).map(|c| c.join(" ")).collect() }
}

/// 选中当前章指定段落，计算真实 EPUB CFI 锚点并打开批注浮条。
pub fn epub_select_paragraph(doc: &EpubDocument, view: &mut EpubReaderViewState, para_idx: usize) {
    let (Some(para), Some(ch)) = (view.chapter_paragraphs.get(para_idx).cloned(), doc.chapters().get(view.chapter_index)) else { return };
    let start = ch.plain_text[..ch.plain_text.find(&para).unwrap_or(0)].chars().count();
    view.selected_cfi = build_chapter_cfi(ch.spine_index, &ch.id, start, start + para.chars().count());
    (view.selected_para_idx, view.selected_text, view.popover_open) = (Some(para_idx), para, true);
    view.popover_comment.clear();
}

/// 执行 EPUB 全书检索并自动跳转至首处命中所在章节。
pub fn epub_search_book(doc: &EpubDocument, view: &mut EpubReaderViewState, query: &str) {
    view.search_query = query.to_owned();
    view.search_matches = search_chapters(&doc.chapter_plain_texts(), query, false, 64).into_iter().map(|m| {
        let ch_id = doc.chapters().get(m.spine_index).map(|c| c.id.as_str()).unwrap_or("ch");
        EpubSearchHitView { chapter_index: m.spine_index, char_offset: m.offset, excerpt: m.excerpt, cfi: build_chapter_cfi(m.spine_index, ch_id, m.offset, m.offset + m.exact.chars().count()) }
    }).collect();
    view.match_index = 0;
    if let Some(first) = view.search_matches.first() { epub_load_chapter(doc, view, first.chapter_index); }
}

/// 在全书检索命中之间前后循环跳转（自动跨章切换）。
pub fn epub_step_match(doc: &EpubDocument, view: &mut EpubReaderViewState, delta: isize) {
    if view.search_matches.is_empty() { return; }
    view.match_index = ((view.match_index as isize + delta).rem_euclid(view.search_matches.len() as isize)) as usize;
    epub_load_chapter(doc, view, view.search_matches[view.match_index].chapter_index);
}

impl AppState {
    /// 将 EPUB CFI 划选批注（含 `position.cfi` 与 `text_anchor`）持久化到 SQLite。
    #[allow(clippy::too_many_arguments)]
    pub fn save_epub_annotation(&mut self, paper_id: &PaperId, kind: &str, color_hex: u32, text: &str, comment: &str, cfi: &str, doc: Option<&EpubDocument>, chapter_idx: usize, fx: &mut DispatchEffects) -> Option<String> {
        let clean = text.trim();
        if clean.is_empty() || cfi.trim().is_empty() { return None; }
        let mut paper = self.workspace_ref().papers.iter().find(|p| &p.id == paper_id)?.clone();
        let (now, ann_id) = (now_millis(), format!("ann_epub_{}_{}", now_millis(), self.next_seq()));
        let att_id = paper.attachments.iter().find(|a| a.kind == "epub").or_else(|| paper.attachments.first()).map(|a| a.id.as_str().to_owned()).unwrap_or_else(|| format!("att_epub_{}", paper.id.as_str()));
        let (prefix, suffix) = extract_anchor_context(doc, chapter_idx, clean);
        paper.pdf_annotations.push(AnnotationSnapshot {
            id: ann_id.clone(), attachment_id: att_id, source_library_id: None, zotero_key: None,
            kind: match kind { "underline" | "note" => kind, _ => "highlight" }.into(),
            color: format!("#{color_hex:06x}"), text: clean.to_owned(), comment: comment.trim().to_owned(),
            position: AnnotationPositionSnapshot { page_index: None, rects: Vec::new(), cfi: Some(cfi.to_owned()), text_anchor: Some(TextAnchorSnapshot { exact: clean.chars().take(2000).collect(), prefix, suffix }), points: None },
            tags: Vec::new(), image_path: None, cloud_name: None, cloud_hash: None, cloud_size: None, source_status: None, created_at: now, updated_at: now,
        });
        paper.updated_at = now; normalize_paper(&mut paper);
        self.upsert_paper_quiet(paper); self.flush_and_rebuild();
        fx.toast = Some("已保存 EPUB 批注并落盘 SQLite".into());
        Some(ann_id)
    }

    /// 统一分发独立 EPUB 视图的导航、字号、检索、CFI 批注与朗读控制动作。
    pub fn dispatch_epub_action(&mut self, doc: &EpubDocument, view: &mut EpubReaderViewState, tts: &mut EpubTtsController, action: EpubAction, fx: &mut DispatchEffects) {
        match action {
            EpubAction::PrevChapter => epub_load_chapter(doc, view, view.chapter_index.saturating_sub(1)),
            EpubAction::NextChapter => epub_load_chapter(doc, view, view.chapter_index + 1),
            EpubAction::JumpChapter(idx) => epub_load_chapter(doc, view, idx),
            EpubAction::SetFontSize(px) => view.prefs.set_font_size(px),
            EpubAction::ToggleToc => view.prefs.toc_open = !view.prefs.toc_open,
            EpubAction::SetTheme(theme) => view.prefs.theme = theme,
            EpubAction::Search(q) => epub_search_book(doc, view, &q),
            EpubAction::PrevMatch => epub_step_match(doc, view, -1),
            EpubAction::NextMatch => epub_step_match(doc, view, 1),
            EpubAction::SelectParagraph { para_idx, .. } => epub_select_paragraph(doc, view, para_idx),
            EpubAction::SaveAnnotation { kind, color_hex, text, comment, cfi } => {
                if self.save_epub_annotation(&view.paper_id, &kind, color_hex, &text, &comment, &cfi, Some(doc), view.chapter_index, fx).is_some() {
                    view.popover_open = false;
                    if let Some(p) = self.workspace_ref().papers.iter().find(|p| p.id == view.paper_id) { view.annotations = project_paper_annotations(p); }
                }
            }
            EpubAction::DismissPopover => view.popover_open = false,
            EpubAction::TtsPlayPause => handle_tts_play_pause(doc, view, tts, fx),
            EpubAction::TtsStop => { tts.stop(); tts.sync_to_view(view); }
            EpubAction::TtsSetRateX10(r) => { tts.set_rate_x10(r); tts.sync_to_view(view); }
            EpubAction::CloseTab => { tts.stop(); self.close_reader_tab(&view.tab_id); }
        }
    }
}

/// 处理 EPUB 朗读的开始/暂停/继续切换。
fn handle_tts_play_pause(doc: &EpubDocument, view: &mut EpubReaderViewState, tts: &mut EpubTtsController, fx: &mut DispatchEffects) {
    let res = if tts.is_playing() { tts.toggle_pause().map(|_| ()) } else {
        let text = doc.chapters().get(view.chapter_index).map(|c| c.plain_text.as_str()).unwrap_or("");
        tts.start_chapter(view.chapter_index, doc.chapters().len(), text)
    };
    if let Err(err) = res { fx.toast = Some(err); }
    tts.sync_to_view(view);
}

/// 从章节纯文本中提取批注摘录的前后各 32 字符作为 `textAnchor` 上下文。
fn extract_anchor_context(doc: Option<&EpubDocument>, chapter_idx: usize, exact: &str) -> (String, String) {
    let Some(plain) = doc.and_then(|d| d.chapters().get(chapter_idx)).map(|c| c.plain_text.as_str()) else { return (String::new(), String::new()); };
    let Some(pos) = plain.find(exact) else { return (String::new(), String::new()); };
    let prefix: String = plain[..pos].chars().rev().take(32).collect::<Vec<_>>().into_iter().rev().collect();
    let suffix: String = plain[pos + exact.len()..].chars().take(32).collect();
    (prefix, suffix)
}
