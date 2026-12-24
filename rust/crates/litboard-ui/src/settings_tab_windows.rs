//! 渲染标签页和窗口偏好，修改后即时保存。

use crate::settings_dialog::settings_card;
use crate::settings_state::{NewLibraryTabLocation, SettingsViewState, TabTitleFormat};
use crate::theme::UiPalette;
use crate::{SettingsAction, UiAction};
use cpui::Ui;

/// 渲染新标签位置、标题和默认打开方式。
pub(super) fn render(ui: &mut Ui<'_>, prefs: &mut SettingsViewState, p: &UiPalette, actions: &mut Vec<UiAction>) {
    settings_card(ui, p.t("标签页和窗口", "Tabs & Windows"), p, |ui| {
        let changed = library_location(ui, prefs, p) | title_format(ui, prefs, p)
            | ui.checkbox(&mut prefs.open_reader_in_window, p.t("在新窗口打开 PDF 和 EPUB", "Open PDF and EPUB in a new window")).changed()
            | ui.checkbox(&mut prefs.open_note_in_window, p.t("在新窗口打开笔记", "Open notes in a new window")).changed();
        if changed { actions.push(UiAction::Settings(SettingsAction::SaveNow)); }
    });
}

/// 选择新文献库标签的位置。
fn library_location(ui: &mut Ui<'_>, prefs: &mut SettingsViewState, p: &UiPalette) -> bool {
    use NewLibraryTabLocation::{AllLibrary, LastLocation};
    ui.text(p.t("新库标签的初始位置", "New library tab location")).text_sm();
    let mut selected = usize::from(prefs.new_library_tab_location == AllLibrary);
    let changed = ui.segmented(&mut selected).small().children(|group| {
        group.item(0, p.t("上次位置", "Last location"));
        group.item(1, p.t("全部文献", "All papers"));
    });
    if changed { prefs.new_library_tab_location = [LastLocation, AllLibrary][selected]; }
    changed
}

/// 选择阅读标签标题的显示顺序。
fn title_format(ui: &mut Ui<'_>, prefs: &mut SettingsViewState, p: &UiPalette) -> bool {
    use TabTitleFormat::{AuthorYearTitle, Filename, TitleAuthorYear};
    ui.text(p.t("阅读标签标题", "Reader tab title")).text_sm();
    let formats = [TitleAuthorYear, AuthorYearTitle, Filename];
    let mut selected = formats.iter().position(|format| *format == prefs.tab_title_format).unwrap_or(0);
    let changed = ui.segmented(&mut selected).small().children(|group| {
        group.item(0, p.t("标题 · 作者 · 年份", "Title · Author · Year"));
        group.item(1, p.t("作者 · 年份 · 标题", "Author · Year · Title"));
        group.item(2, p.t("文件名", "Filename"));
    });
    if changed { prefs.tab_title_format = formats[selected]; }
    changed
}
