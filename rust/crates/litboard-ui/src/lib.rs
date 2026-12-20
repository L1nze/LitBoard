//! LitBoard CPUI 纯界面层：仅消费状态投影并产出 `UiAction`，不触碰数据库与系统 IO。

#![forbid(unsafe_code)]

mod dialogs;
mod layout;
pub mod state;
pub mod theme;

use cpui::Ui;
pub use state::{FolderItemView, LibraryScope, PaperRowView, UiAction, UiViewState};
pub use theme::{
    UiAppearance, UiLanguage, install_translations, litboard_dark_theme, litboard_light_theme,
};

/// 声明式绘制 LitBoard 主工作区并收集本帧用户动作。
pub fn render_workspace(ui: &mut Ui<'_>, state: &mut UiViewState) -> Vec<UiAction> {
    let mut actions = Vec::new();
    ui.column().fill().children(|ui| {
        layout::render_toolbar(ui, state, &mut actions);
        if let Some(banner) = state.status_banner.clone() {
            ui.row().w_fill().px(14).py(6).bg_surface().bordered().children(|ui| {
                ui.text(banner).muted();
            });
        }
        ui.row().fill().children(|ui| {
            layout::render_sidebar(ui, state, &mut actions);
            ui.column().fill().p(10).children(|ui| {
                layout::render_paper_table(ui, state, &mut actions);
            });
            layout::render_inspector_pane(ui, state, &mut actions);
        });
    });
    dialogs::render_detail_drawer(ui, state, &mut actions);
    dialogs::render_dialogs(ui, state, &mut actions);
    actions
}
