//! 章节排版与句子级选区。
#![forbid(unsafe_code)]
use super::{EpubAction, UiPalette};
use cpui::{Ui, Color, Bitmap};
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

/// 根据界面语言显示章节进度。
pub(super) fn progress(idx: usize, count: usize, palette: &UiPalette) -> String {
    if palette.language != crate::UiLanguage::EnUs { return super::chapter_progress_label(idx, count); }
    let n = count.max(1);
    let page = idx.saturating_add(1).min(n);
    format!("Chapter {page}/{n} · {}%", page.saturating_mul(100) / n)
}
