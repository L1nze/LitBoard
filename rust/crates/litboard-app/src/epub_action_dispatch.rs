//! 分发 EPUB 章节导航、选区批注和朗读。

use super::{EpubTtsController, epub_load_chapter, epub_search_book, epub_select_paragraph, epub_select_range, epub_step_match, navigation};
use crate::state::{AppState, DispatchEffects};
use litboard_reader_epub::EpubDocument;
use litboard_ui::epub_reader::{EpubAction, EpubReaderViewState};

impl AppState {
    /// 分发章节、检索与选区动作。
    pub fn dispatch_epub_action(
        &mut self, doc: &EpubDocument, view: &mut EpubReaderViewState, tts: &mut EpubTtsController,
        action: EpubAction, fx: &mut DispatchEffects,
    ) {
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
            EpubAction::SelectRange(i, lo, hi) => epub_select_range(doc, view, i, lo, hi),
            EpubAction::SelectParagraph { para_idx, .. } => epub_select_paragraph(doc, view, para_idx),
            EpubAction::VisibleParagraph { chapter, para } => { navigation::update_visible(doc, view, chapter, para); }
            rest => self.dispatch_epub_annotation_or_speech(doc, view, tts, rest, fx),
        }
    }

    /// 处理批注保存、取消和朗读。
    fn dispatch_epub_annotation_or_speech(
        &mut self, doc: &EpubDocument, view: &mut EpubReaderViewState, tts: &mut EpubTtsController,
        action: EpubAction, fx: &mut DispatchEffects,
    ) {
        match action {
            EpubAction::SaveAnnotation { kind, color_hex, text, comment, cfi } => {
                if self.save_epub_for_tab(&view.tab_id, &view.paper_id, &kind, color_hex, &text, &comment, &cfi, Some(doc), view.chapter_index, fx).is_some() {
                    self.refresh_saved_epub_mark(doc, view);
                }
            }
            EpubAction::DismissPopover => {
                view.popover_open = false;
                view.popover_comment.clear();
            }
            EpubAction::TtsPlayPause => self.handle_tts_play_pause(doc, view, tts, fx),
            EpubAction::TtsStop => { tts.stop_if_owner(&view.tab_id); tts.sync_to_view(view); }
            EpubAction::TtsSetRateX10(r) => { tts.set_rate_x10(r); tts.sync_to_view(view); }
            EpubAction::CloseTab => { tts.stop_if_owner(&view.tab_id); self.close_reader_tab(&view.tab_id); }
            _ => {}
        }
    }
}
