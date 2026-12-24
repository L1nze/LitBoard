//! 系统语音后端与章节自动续播。

use super::{EpubTtsController, TtsAdvanceOutcome, TtsBackend, epub_load_chapter};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_reader_epub::EpubDocument;
use litboard_ui::epub_reader::EpubReaderViewState;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// 通过独立进程调用系统语音合成。
#[derive(Default)]
pub struct WindowsSapiTtsBackend { active_child: Mutex<Option<Child>> }

impl WindowsSapiTtsBackend {
    /// 创建系统朗读后端。
    pub fn new() -> Self { Self::default() }

    /// 结束当前朗读并回收子进程。
    fn kill_child(&self) {
        if let Ok(mut slot) = self.active_child.lock() && let Some(mut c) = slot.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for WindowsSapiTtsBackend {
    /// 退出时回收朗读进程。
    fn drop(&mut self) { self.kill_child(); }
}

impl TtsBackend for WindowsSapiTtsBackend {
    /// 使用环境变量传递朗读文本。
    fn speak(&self, text: &str, rate_x10: u8) -> Result<(), String> {
        self.kill_child();
        let sapi_rate = ((i32::from(rate_x10.clamp(8, 20)) - 10) * 5 / 10).clamp(-4, 6);
        let script = format!("$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = {sapi_rate}; $s.Speak($env:LITBOARD_TTS_TEXT)");
        let mut slot = self.active_child.lock().map_err(|e| e.to_string())?;
        let child = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("LITBOARD_TTS_TEXT", text).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
            .map_err(|e| format!("启动 SAPI 朗读失败：{e}"))?;
        *slot = Some(child);
        Ok(())
    }

    /// 仅消费一次正常退出事件。
    fn try_poll_finished(&self) -> Result<bool, String> {
        let mut slot = self.active_child.lock().map_err(|e| e.to_string())?;
        let Some(child) = slot.as_mut() else { return Ok(false) };
        let Some(status) = child.try_wait().map_err(|e| e.to_string())? else { return Ok(false) };
        *slot = None;
        if status.success() { Ok(true) } else { Err(format!("系统朗读失败：{status}")) }
    }

    /// 暂停后从当前句重新开始。
    fn pause(&self) -> Result<(), String> { self.kill_child(); Ok(()) }
    /// 由控制器重新播放暂停的句子。
    fn resume(&self) -> Result<(), String> { Ok(()) }
    /// 停止当前语音。
    fn stop(&self) -> Result<(), String> { self.kill_child(); Ok(()) }
}

impl AppState {
    /// 注入可替换的系统语音后端。
    pub fn set_epub_tts_backend(&mut self, backend: Arc<dyn TtsBackend>) {
        self.epub_tts.stop();
        self.epub_tts = EpubTtsController::new(backend);
    }

    /// 离开标签时结束该标签的交互。
    pub(crate) fn finish_epub_navigation(&mut self, previous: Option<&str>) {
        let Some(previous) = previous.filter(|id| self.view.active_tab_id.as_deref() != Some(*id)) else { return };
        self.stop_epub_speech(previous);
        if let Some(view) = self.view.reader_workbench.epub_views.get_mut(previous)
            && (!view.popover_open || view.popover_comment.trim().is_empty())
        {
            view.popover_open = false;
            view.selected_para_idx = None;
            view.selected_text.clear();
            view.pending_scroll_para = Some(view.visible_para);
        }
    }

    /// 只结束已离开的朗读会话。
    pub(crate) fn stop_epub_speech(&mut self, tab_id: &str) {
        if self.epub_tts.owner.as_deref() != Some(tab_id) { return; }
        self.epub_tts.stop();
        if let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) {
            self.epub_tts.sync_to_view(view);
        }
    }

    /// 朗读会话始终归属于启动它的标签。
    pub(super) fn handle_tts_play_pause(&mut self, doc: &EpubDocument, view: &mut EpubReaderViewState, tts: &mut EpubTtsController, fx: &mut DispatchEffects) {
        if let Some(owner) = tts.owner.clone().filter(|id| id != &view.tab_id) {
            tts.stop();
            if let Some(old) = self.view.reader_workbench.epub_views.get_mut(&owner) { tts.sync_to_view(old); }
        }
        let res = if tts.is_playing() { tts.toggle_pause().map(|_| ()) } else {
            let text = view.chapter_paragraphs.get(view.visible_para..).unwrap_or_default().join("\n");
            if doc.chapters().get(view.chapter_index).is_none_or(|chapter| chapter.plain_text.trim().is_empty()) {
                Err("本章没有可朗读的文本".into())
            } else { tts.start_chapter(view.chapter_index, doc.chapters().len(), &text) }
        };
        match res {
            Ok(()) => tts.owner = Some(view.tab_id.clone()),
            Err(err) => { tts.stop(); fx.toast = Some(err); }
        }
        tts.sync_to_view(view);
    }

    /// 非阻塞续播并持久化新章节。
    pub(crate) fn poll_epub_tts(&mut self) -> Option<String> {
        let id = self.epub_tts.owner.clone()?;
        let Some(LoadedReaderDoc::Epub(doc)) = self.open_docs.get(&id) else { self.epub_tts.stop(); return None };
        let Some(view) = self.view.reader_workbench.epub_views.get_mut(&id) else { self.epub_tts.stop(); return None };
        let result = self.epub_tts.try_poll_finished(|i| doc.chapters().get(i).map(|c| c.plain_text.clone()));
        if matches!(result, Ok(None)) { return None; }
        self.epub_tts.sync_to_view(view);
        match result {
            Ok(Some(TtsAdvanceOutcome::AdvancedChapter(i))) => {
                epub_load_chapter(doc, view, i);
                self.sync_epub_position(&id);
                self.persist_reader_position(&id);
                None
            }
            Err(err) => Some(err),
            _ => None,
        }
    }
}
