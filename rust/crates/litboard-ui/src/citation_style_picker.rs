//! 引用弹窗与 Word 共用的样式选择控件。

use crate::integration_state::{CslAction, CslTarget, IntegrationAction, WordStyleOption};
use crate::{UiAction, UiPalette};
use cpui::{IconName, Ui};

pub(super) struct StylePicker<'a> {
    pub(super) selected: &'a str,
    pub(super) custom: &'a [(String, String)],
    pub(super) online_id: &'a mut String,
}

impl StylePicker<'_> {
    /// 提供内置、已保存样式和本地导入入口。
    pub(super) fn render(&mut self, ui: &mut Ui<'_>, target: CslTarget, lang: crate::UiLanguage, actions: &mut Vec<UiAction>) {
        use crate::research_view::t;
        ui.column().w_fill().gap(5).children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(t(lang, "引文格式", "Style")).text_sm().font_semibold();
                let options = self.options(lang);
                let mut selection = self.selected.to_owned();
                if ui.select(&mut selection, &options).w_fill().small().changed() {
                    push(actions, target, CslAction::Select(selection));
                }
                if ui.button(t(lang, "导入本地 .csl…", "Import .csl…")).icon(IconName::FolderOpen).outline().small().clicked() {
                    push(actions, target, CslAction::Import);
                }
            });
            self.render_online(ui, target, lang, actions);
        });
    }

    /// 列出内置、导入及已经下载的样式。
    fn options(&self, lang: crate::UiLanguage) -> Vec<(String, String)> {
        let mut options: Vec<_> = WordStyleOption::ALL.into_iter().filter(|style| !style.id().is_empty())
            .map(|style| (style.id().into(), builtin_label(style, lang).into())).collect();
        options.extend_from_slice(self.custom);
        if !self.selected.is_empty() && !options.iter().any(|(key, _)| key == self.selected) {
            options.push((self.selected.to_owned(), builtin_label(WordStyleOption::CustomCsl, lang).into()));
        }
        options
    }

    /// 只在点击时请求获取官方样式。
    fn render_online(&mut self, ui: &mut Ui<'_>, target: CslTarget, lang: crate::UiLanguage, actions: &mut Vec<UiAction>) {
        use crate::research_view::t;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let hint = t(lang, "官方 CSL 样式 ID（例如 nature）", "Official CSL style ID, e.g. nature");
            ui.text_input(self.online_id).placeholder(hint).w_fill().small();
            if ui.button(t(lang, "获取样式", "Get style")).icon(IconName::Download).outline().small()
                .disabled(self.online_id.trim().is_empty()).clicked()
            {
                push(actions, target, CslAction::Fetch(self.online_id.trim().into()));
            }
        });
    }
}

/// 仅按内置枚举翻译样式名。
fn builtin_label(style: WordStyleOption, lang: crate::UiLanguage) -> &'static str {
    use WordStyleOption::*;
    if lang == crate::UiLanguage::ZhCn { return style.label(); }
    match style {
        Gbt7714 => "GB/T 7714 numeric (NSFC)",
        Gbt7714AuthorDate => "GB/T 7714 author-date",
        ElsevierTitles => "Elsevier numeric with titles",
        ElsevierVancouver => "Elsevier Vancouver numeric",
        ChicagoAuthorDate => "Chicago author-date",
        ChicagoNotes => "Chicago notes and bibliography",
        CustomCsl => "Custom CSL",
        _ => style.label(),
    }
}

/// 向应用分发带目标的样式动作。
pub(super) fn push(actions: &mut Vec<UiAction>, target: CslTarget, action: CslAction) {
    actions.push(UiAction::Integration(IntegrationAction::Csl(target, action)));
}

/// 显示当前 CSL 请求状态。
pub(super) fn show_status(ui: &mut Ui<'_>, palette: &UiPalette, text: &str) {
    if !text.is_empty() {
        ui.text(text).text_sm().text_color(palette.accent_text);
    }
}
