//! 章节排版与句子级选区。
#![forbid(unsafe_code)]
use super::{EpubAction, EpubReaderViewState, UiPalette};
use cpui::{Ui, Color, Bitmap, CursorIcon, Rect};
use litboard_reader_epub::blocks::Block;

/// 排版结构块并保留行内样式。
pub(super) fn render(ui: &mut Ui<'_>, block: &Block, size: i32, fg: Color, palette: &UiPalette) {
    match block {
        Block::Heading(level,s) => { ui.text(s).text_size(size + 10 - i32::from(*level)).font_bold().text_color(fg); }
        Block::Quote(s) => { ui.text(format!("│  {s}")).text_size(size).text_color(palette.accent_text); }
        Block::ListItem(s) => { ui.text(format!("•  {s}")).text_size(size).text_color(fg); }
        Block::Table(rows) => crate::markdown_math::render_md_table(ui, rows, palette),
        Block::Image { alt, width, height, rgba_bytes } => {
            if let Some(bitmap) = Bitmap::from_rgba(*width, *height, rgba_bytes.clone()) {
                let w = ui.available_width().min(*width as f32);
                ui.image(&bitmap).size(w, w * *height as f32 / *width as f32);
            }
            if !alt.is_empty() { ui.text(alt).text_sm().muted(); }
        }
        Block::Paragraph(spans) => {
            ui.rich_text::<()>(|t| for s in spans {
                if s.link.is_some() { t.text(&s.text).text_color(palette.accent_text).underline(); }
                else if s.bold { t.bold(&s.text); }
                else if s.italic { t.italic(&s.text); }
                else if s.code { t.code(&s.text); }
                else { t.text(&s.text); }
            }).text_size(size).text_color(fg).w_fill();
        }
    }
}

/// 逐句计算字符偏移，重复句可独立定位。
pub(super) fn sentences(ui: &mut Ui<'_>, index: usize, para: &str, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let mut cursor = 0;
    for sentence in para.split_inclusive(['。','！','？','.','!','?']) {
        let start = cursor + sentence.chars().take_while(|c| c.is_whitespace()).count();
        cursor += sentence.chars().count();
        let text = sentence.trim();
        if text.is_empty() || text == para { continue; }
        let label: String = text.chars().take(46).collect();
        if ui.button(format!("{} · {label}", palette.t("选句", "Select"))).small().outline().clicked() {
            actions.push(EpubAction::SelectRange(index,start,start + text.chars().count()));
        }
    }
}

/// 渲染章节正文并滚动到准确的查找或阅读位置。
pub(super) fn render_body(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    let (paper_bg, fg, _, _) = state.prefs.theme.colors();
    let font = i32::from(state.prefs.font_size);
    let mut paragraphs = Vec::with_capacity(state.chapter_paragraphs.len());
    let key = ("epub-chapter", state.chapter_index);
    let (_, scroll) = ui.key(key, |ui| ui.scroll().fill().p(20).gap(12).bg(paper_bg).children_with_response(|ui| {
        ui.text(&state.chapter_title).text_size(font + 4).font_bold().text_color(fg);
        for (idx, para) in state.chapter_paragraphs.iter().enumerate() {
            let rect = render_paragraph(ui, state, palette, idx, para, actions);
            paragraphs.push((idx, rect, !para.trim().is_empty()));
        }
    }));
    sync_viewport(ui, state, &scroll, &paragraphs, actions);
}

/// 先落实跳转，再报告首个可见文本段。
fn sync_viewport(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, scroll: &cpui::Response, paragraphs: &[(usize, Rect, bool)], actions: &mut Vec<EpubAction>) {
    let viewport = ui.scroll_viewport(scroll);
    if viewport.is_none() && state.pending_scroll_para.is_none() && state.visible_para > 0 {
        state.pending_scroll_para = Some(state.visible_para);
    }
    if let Some(idx) = state.pending_scroll_para {
        let Some((_, target, _)) = paragraphs.get(idx) else { state.pending_scroll_para = None; return };
        if let Some(host) = viewport.filter(|host| host.h > 0.0 && target.h > 0.0) {
            let offset = if idx == 0 { 0.0 } else { ui.scroll_offset(scroll) + target.y - host.y - 2.0 };
            ui.set_scroll_offset(scroll, offset.max(0.0));
            state.pending_scroll_para = None;
        }
        ui.request_repaint_after(std::time::Duration::from_millis(16));
    } else if let Some(host) = viewport {
        let first = paragraphs.iter().find(|(_, rect, text)| {
            *text && rect.h > 0.0 && rect.y + rect.h > host.y + 1.0 && rect.y < host.y + host.h
        });
        if let Some(&(para, _, _)) = first && para != state.visible_para {
            actions.insert(0, EpubAction::VisibleParagraph { chapter: state.chapter_index, para });
        }
    }
}

/// CFI 命中或批注只高亮实际段落。
fn render_paragraph(ui: &mut Ui<'_>, state: &EpubReaderViewState, palette: &UiPalette, idx: usize, para: &str, actions: &mut Vec<EpubAction>) -> Rect {
    let (paper_bg, fg, muted, card_bg) = state.prefs.theme.colors();
    let font = i32::from(state.prefs.font_size);
    let selected = state.selected_para_idx == Some(idx);
    let annotated = state.annotation_paragraphs.get(&state.chapter_index).is_some_and(|items| items.contains(&idx));
    let matched = state.search_match_para == Some(idx);
    let bg = if selected || matched { palette.accent_soft } else if annotated { palette.amber_soft } else { paper_bg };
    let (_, resp) = ui.column().w_fill().p(8).rounded(6).bg(bg).hover(|s| s.bg(card_bg)).children_with_response(|ui| {
        if let Some(block) = state.blocks.get(idx) { render(ui, block, font, fg, palette); }
        else { ui.text(para).text_size(font).text_color(fg); }
        if selected { sentences(ui, idx, para, palette, actions); }
        if annotated { ui.text(palette.t("已含批注", "Annotated")).text_sm().text_color(muted); }
    });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() && (!selected || !state.popover_open) && !para.is_empty() {
        actions.push(EpubAction::SelectParagraph { para_idx: idx, text: para.to_owned() });
    }
    resp.rect()
}

/// 根据界面语言显示章节进度。
pub(super) fn progress(idx: usize, count: usize, palette: &UiPalette) -> String {
    if palette.language != crate::UiLanguage::EnUs { return super::chapter_progress_label(idx, count); }
    let n = count.max(1);
    let page = idx.saturating_add(1).min(n);
    format!("Chapter {page}/{n} · {}%", page.saturating_mul(100) / n)
}
