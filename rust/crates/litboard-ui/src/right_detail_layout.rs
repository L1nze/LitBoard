//! 文献检查器共用的章节标识和折叠标题。

use crate::{UiAction, UiViewState};
use cpui::Ui;

#[derive(Clone, Copy)]
pub(crate) enum DetailSection {
    Info,
    Attachments,
    Tags,
    Folders,
    Related,
    Abstract,
    Notes,
}

/// 布局偏好允许保存的详情章节标识。
pub const DETAIL_SECTION_KEYS: [&str; 7] = [
    DetailSection::Info.key(), DetailSection::Attachments.key(), DetailSection::Tags.key(),
    DetailSection::Folders.key(), DetailSection::Related.key(), DetailSection::Abstract.key(),
    DetailSection::Notes.key(),
];

impl DetailSection {
    /// 返回不随语言、选中文献改变的标识。
    const fn key(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Attachments => "attachments",
            Self::Tags => "tags",
            Self::Folders => "folders",
            Self::Related => "related",
            Self::Abstract => "abstract",
            Self::Notes => "notes",
        }
    }

    /// 按窗口布局读取章节的展开状态。
    pub(crate) fn is_open(self, state: &UiViewState) -> bool {
        !state.collapsed_detail_sections.contains(self.key())
    }

    /// 用固定章节作用域隔离编辑器和按钮。
    pub(crate) fn group(self, ui: &mut Ui<'_>, body: impl FnOnce(&mut Ui<'_>)) {
        ui.key(("detail-section", self.key()), |ui| {
            ui.column().w_fill().gap(7).children(|ui| {
                if !matches!(self, Self::Info) { ui.separator(); }
                body(ui);
            });
        });
    }

    /// 响应左侧标题，右侧动作独立命中。
    pub(crate) fn heading(
        self, ui: &mut Ui<'_>, title: &str, open: bool, actions: &mut Vec<UiAction>,
        controls: impl FnOnce(&mut Ui<'_>, &mut Vec<UiAction>),
    ) {
        let mut requested = open;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.column().w_fill().children(|ui| {
                let mut theme = ui.theme();
                theme.font_size = theme.font_size_sm;
                theme.row_height = theme.control_height_sm;
                ui.with_theme(theme, |ui| {
                    ui.collapsible(title).open(&mut requested).children(|_| {});
                });
            });
            controls(ui, actions);
        });
        if requested != open { actions.push(UiAction::ToggleDetailSection(self.key().to_owned())); }
    }
}
